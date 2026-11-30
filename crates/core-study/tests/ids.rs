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
    assert_eq!(lines[4], "Water crossing a membrane.");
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
