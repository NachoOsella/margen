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

/// The id at the end of a line, `^` included.
fn trailing(line: &str) -> &str {
    let id = line
        .rsplit_once(' ')
        .map(|(_, id)| id)
        .expect("the line has an id");
    let hex = id.strip_prefix("^c-").expect("an id starts with ^c-");
    assert!(
        (4..=6).contains(&hex.len()),
        "{id} has four to six hex digits"
    );
    assert!(
        hex.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{id} is hex"
    );
    id
}

/// `source` without the ids this crate writes.
fn without_ids(source: &str) -> String {
    let lines: Vec<&str> = source
        .lines()
        .map(|line| match line.rfind(" ^c-") {
            Some(at) => &line[..at],
            None => line,
        })
        .collect();
    lines.join("\n")
}

#[test]
fn inserts_an_id_on_every_card_line() {
    let source = concat!(
        "What is a mutex? :: A lock\n",
        "\n",
        "Mutex ::: A lock\n",
        "\n",
        "Why is it blue?\nbecause of scattering\n?\n",
        "then the sky looks blue\n",
        "\n",
        "The ==TCP== handshake\n",
    );
    let mut used = HashSet::new();
    let edited = insert_missing_ids(source, &locks(), &mut used);

    let lines: Vec<&str> = edited.lines().collect();
    assert_eq!(lines.len(), 10);
    assert!(lines[0].starts_with("What is a mutex? :: A lock "));
    assert!(lines[1].is_empty());
    assert!(lines[2].starts_with("Mutex ::: A lock "));
    assert!(lines[6].starts_with("? "));
    assert_eq!(lines[7], "then the sky looks blue");
    assert!(lines[9].starts_with("The ==TCP== handshake "));
    assert_eq!(without_ids(&edited), source.trim_end());
    assert_eq!(used.len(), 4);
}

#[test]
fn the_id_goes_on_the_marker_line() {
    let source = "Why is it blue?
because of scattering
?
The sky scatters light.
";
    let mut used = HashSet::new();
    let edited = insert_missing_ids(source, &locks(), &mut used);

    let lines: Vec<&str> = edited.lines().collect();
    assert!(lines[2].starts_with("? "));
    assert_eq!(lines[3], "The sky scatters light.");
    assert_eq!(extract(&edited, &locks())[0].lines, 0..4);
}

#[test]
fn the_id_goes_on_the_heading_line() {
    let source = "#flashcards

# What is osmosis?
Water crossing a membrane.
";
    let mut used = HashSet::new();
    let edited = insert_missing_ids(source, &locks(), &mut used);

    let lines: Vec<&str> = edited.lines().collect();
    assert!(lines[2].starts_with("# What is osmosis? "));
    assert_eq!(lines[3], "Water crossing a membrane.");
}

#[test]
fn never_writes_an_id_after_a_closing_fence() {
    let source = concat!(
        "#flashcards\n",
        "\n",
        "# A code card\n",
        "```rust\n",
        "let lock = Mutex::new(0);\n",
        "```\n",
    );
    let mut used = HashSet::new();
    let edited = insert_missing_ids(source, &locks(), &mut used);

    let lines: Vec<&str> = edited.lines().collect();
    let fences: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("```"))
        .collect();
    assert_eq!(fences, ["```rust", "```"]);
    assert!(lines[2].starts_with("# A code card "));
    assert_eq!(without_ids(&edited), source.trim_end());
}

#[test]
fn a_code_answer_keeps_its_fences_and_takes_the_id_on_the_marker() {
    let source = "What does this print?\n?\n```rust\n1 + 1\n```\n";
    let mut used = HashSet::new();
    let edited = insert_missing_ids(source, &locks(), &mut used);

    let lines: Vec<&str> = edited.lines().collect();
    assert!(lines[1].starts_with("? "));
    assert_eq!(lines[3], "1 + 1");
    assert_eq!(lines[4], "```");
    let cards = extract(&edited, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].back, "```rust\n1 + 1\n```");
}

#[test]
fn insertion_is_idempotent() {
    let source = "Mutex :: A lock\n\n==Blanks== and ==more==\n";
    let mut used = HashSet::new();
    let once = insert_missing_ids(source, &locks(), &mut used);
    let ids = used.clone();

    let twice = insert_missing_ids(&once, &locks(), &mut used);
    assert_eq!(twice, once);
    assert_eq!(used, ids);
}

#[test]
fn keeps_the_id_when_the_card_text_changes() {
    let mut used = HashSet::new();
    let edited = insert_missing_ids("What is a mutex? :: A lock\n", &locks(), &mut used);
    let id = trailing(edited.trim_end()).to_string();

    let changed = edited.replace("A lock", "A mutual exclusion lock");
    let again = insert_missing_ids(&changed, &locks(), &mut used);

    assert_eq!(again, changed);
    let cards = extract(&again, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some(&id[1..]));
    assert_eq!(cards[0].back, "A mutual exclusion lock");
}

#[test]
fn finds_an_id_written_on_any_line_of_the_block() {
    let cards = extract("Which lock? ^c-3f9a\n?\nA mutex\n", &locks());

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some("c-3f9a"));
    assert_eq!(cards[0].front, "Which lock?");
    assert_eq!(cards[0].back, "A mutex");
}

#[test]
fn ids_are_unique_within_a_note() {
    let mut used = HashSet::new();
    let edited = insert_missing_ids("Q :: A\n\nQ :: A\n", &locks(), &mut used);

    let ids: Vec<&str> = edited
        .lines()
        .filter(|line| !line.is_empty())
        .map(trailing)
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn ids_are_unique_across_a_vault() {
    let source = "Q :: A\n";
    let mut used = HashSet::new();
    let first = insert_missing_ids(source, &locks(), &mut used);
    let second = insert_missing_ids(source, &note("Notes/Threads.md"), &mut used);

    assert_ne!(trailing(first.trim_end()), trailing(second.trim_end()));
    assert_eq!(used.len(), 2);
}

#[test]
fn never_adds_an_id_inside_a_code_block() {
    let source = "```\nQ :: A\n==B==\n```\n";
    let mut used = HashSet::new();

    assert_eq!(insert_missing_ids(source, &locks(), &mut used), source);
    assert!(used.is_empty());
}

#[test]
fn keeps_the_line_ending() {
    let source = "Q :: A\r\n";
    let mut used = HashSet::new();
    let edited = insert_missing_ids(source, &locks(), &mut used);

    assert!(edited.ends_with("\r\n"));
    let id = trailing(
        edited
            .strip_suffix("\r\n")
            .expect("the line ends with CRLF"),
    );
    assert_eq!(edited, format!("Q :: A {id}\r\n"));
}

#[test]
fn leaves_a_note_without_cards_alone() {
    let source = "# Title\n\nJust prose, with a question?\n";
    let mut used = HashSet::new();

    assert_eq!(insert_missing_ids(source, &locks(), &mut used), source);
    assert!(used.is_empty());
}
