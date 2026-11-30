//! Every card format, and the places a card must not come from.

use core_study::{Card, CardKind, extract};
use core_vault::VaultPath;

fn note() -> VaultPath {
    VaultPath::new("Notes/Locks.md").expect("the test path is valid")
}

fn cards(source: &str) -> Vec<Card> {
    extract(source, &note())
}

#[test]
fn reads_a_single_line_card() {
    let source = "# Locks\n\nWhat is a mutex? :: A mutual exclusion lock\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(card.kind, CardKind::Line);
    assert_eq!(card.front, "What is a mutex?");
    assert_eq!(card.back, "A mutual exclusion lock");
    assert_eq!(card.lines, 2..3);
    assert_eq!(card.cloze, None);
    assert!(!card.reversed);
    assert_eq!(card.id, None);
    assert_eq!(card.note, note());
    assert_eq!(card.key(), None);
}

#[test]
fn reads_a_card_that_already_has_an_id() {
    let cards = cards("Mutex :: A mutual exclusion lock ^c-3f9a\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some("c-3f9a"));
    assert_eq!(cards[0].front, "Mutex");
    assert_eq!(cards[0].back, "A mutual exclusion lock");
    assert_eq!(cards[0].key().as_deref(), Some("c-3f9a"));
}

#[test]
fn reversed_line_produces_both_directions() {
    let cards = cards("Mutex ::: A mutual exclusion lock ^c-3f9a\n");

    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|card| card.kind == CardKind::Reversed));
    assert_eq!(cards[0].front, "Mutex");
    assert_eq!(cards[0].back, "A mutual exclusion lock");
    assert!(!cards[0].reversed);
    assert_eq!(cards[1].front, "A mutual exclusion lock");
    assert_eq!(cards[1].back, "Mutex");
    assert!(cards[1].reversed);
    assert_eq!(cards[0].key().as_deref(), Some("c-3f9a"));
    assert_eq!(cards[1].key().as_deref(), Some("c-3f9a#rev"));
    assert_eq!(cards[0].lines, 0..1);
}

#[test]
fn reads_a_multiline_card_up_to_the_next_blank_line() {
    let source = concat!(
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
    assert_eq!(card.lines, 0..5);
}

#[test]
fn a_multiline_card_needs_a_question_and_an_answer() {
    assert!(cards("?\nAn answer\n").is_empty());
    assert!(cards("A question\n?\n").is_empty());
    assert!(cards("A question\n?\n\nAn answer\n").is_empty());
}

#[test]
fn a_multiline_card_keeps_the_indentation_of_its_answer() {
    let source = "A list?\n?\n- first\n  - nested\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].back, "- first\n  - nested");
}

#[test]
fn cloze_line_produces_one_card_per_blank() {
    let cards = cards("The ==TCP== handshake has ==three== steps\n");

    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].kind, CardKind::Cloze);
    assert_eq!(cards[0].cloze, Some(0));
    assert_eq!(cards[0].front, "The [...] handshake has three steps");
    assert_eq!(cards[0].back, "The TCP handshake has three steps");
    assert_eq!(cards[1].cloze, Some(1));
    assert_eq!(cards[1].front, "The TCP handshake has [...] steps");
    assert_eq!(cards[1].back, cards[0].back);
    assert_eq!(cards[0].lines, 0..1);
}

#[test]
fn clozes_on_one_line_keep_separate_keys() {
    let cards = cards("==One== and ==two== ^c-3f9a\n");

    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].id.as_deref(), Some("c-3f9a"));
    assert_eq!(cards[0].key().as_deref(), Some("c-3f9a#0"));
    assert_eq!(cards[1].key().as_deref(), Some("c-3f9a#1"));
}

#[test]
fn unfinished_and_empty_blanks_are_not_cards() {
    let cards = cards("A ==blank line\n\nA ==== pair\n");

    assert!(cards.is_empty());
}

#[test]
fn heading_cards_come_from_a_flashcards_note() {
    let source = concat!(
        "#flashcards/biology\n",
        "\n",
        "# What is osmosis?\n",
        "Water crossing a membrane.\n",
        "\n",
        "# What is diffusion?\n",
        "Particles spreading out.\n",
    );
    let cards = cards(source);

    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].kind, CardKind::Heading);
    assert_eq!(cards[0].front, "What is osmosis?");
    assert_eq!(cards[0].back, "Water crossing a membrane.");
    assert_eq!(cards[0].lines, 2..4);
    assert_eq!(cards[1].front, "What is diffusion?");
    assert_eq!(cards[1].back, "Particles spreading out.");
    assert_eq!(cards[1].lines, 5..7);
}

#[test]
fn the_flashcards_tag_is_not_an_answer() {
    let source = "# Biology\n#flashcards\n\n## What is osmosis?\nWater crossing a membrane.\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "What is osmosis?");
    assert_eq!(cards[0].back, "Water crossing a membrane.");
}

#[test]
fn a_flashcards_note_uses_heading_cards_only() {
    let cards = cards("#flashcards\n\n# Card\nA :: B\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].kind, CardKind::Heading);
    assert_eq!(cards[0].front, "Card");
    assert_eq!(cards[0].back, "A :: B");
}

#[test]
fn a_heading_without_a_section_is_not_a_card() {
    let cards = cards("#flashcards\n\n# Empty\n\n# Filled\nAnswer\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "Filled");
}

#[test]
fn code_formulas_tables_and_frontmatter_do_not_produce_cards() {
    let source = concat!(
        "---\n",
        "title: A :: B\n",
        "---\n",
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
    let cards = cards("What does `std::mem::swap` do? :: It swaps two values\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "What does `std::mem::swap` do?");
    assert_eq!(cards[0].back, "It swaps two values");
}

#[test]
fn a_cloze_inside_inline_code_is_not_a_blank() {
    assert!(cards("Run `a == b == c` to compare\n").is_empty());
}

#[test]
fn a_code_span_holding_a_lone_question_mark_is_not_a_marker() {
    let cards = cards("`\n?\n`\n");

    assert!(cards.is_empty());
}

#[test]
fn an_empty_half_is_not_a_card() {
    assert!(cards(":: answer\n").is_empty());
    assert!(cards("question ::\n").is_empty());
    assert!(cards("::: answer\n").is_empty());
}

#[test]
fn cards_inside_quotes_and_lists_are_read() {
    let source = concat!("> Mutex :: A lock\n", "\n", "- Thread :: A unit of work\n");
    let cards = cards(source);

    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].front, "> Mutex");
    assert_eq!(cards[0].back, "A lock");
    assert_eq!(cards[1].front, "- Thread");
    assert_eq!(cards[1].back, "A unit of work");
}

#[test]
fn a_heading_line_is_not_a_line_card() {
    assert!(cards("## Mutex :: A lock\n").is_empty());
}

#[test]
fn the_note_path_travels_with_every_card() {
    let note = VaultPath::new("Study/Networks/TCP.md").expect("the test path is valid");
    let cards = extract("Three-way handshake :: SYN, SYN-ACK, ACK\n", &note);

    assert_eq!(cards[0].note, note);
    assert_eq!(cards[0].note.as_str(), "Study/Networks/TCP.md");
}

#[test]
fn a_formula_does_not_split_the_front() {
    let cards = cards("The formula $a::b$ is :: not a card pair\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "The formula $a::b$ is");
    assert_eq!(cards[0].back, "not a card pair");
}

#[test]
fn a_question_can_contain_a_code_block() {
    let source = "What does this print?\n```rust\n1 + 1\n```\n?\n2\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "What does this print?\n```rust\n1 + 1\n```");
    assert_eq!(cards[0].back, "2");
    assert_eq!(cards[0].lines, 0..6);
}

#[test]
fn a_question_mark_inside_a_code_answer_is_not_a_marker() {
    let source = "What is printed?\n?\n```rust\n?\n```\nNothing.\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].back, "```rust\n?\n```\nNothing.");
}
