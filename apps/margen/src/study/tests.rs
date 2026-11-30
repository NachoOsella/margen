//! Session behavior through the real view, with the worker running inline.

use std::path::PathBuf;

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::*;

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock after 1970")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "margen-study-ui-{name}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("the temp vault");
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn session(vault: &Temp) -> Runtime<State> {
    let mut state = State::open_with(vec![vault.0.clone()], true, false);
    state.study = Study::new(true);
    let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.0);
    rt
}

fn press(rt: &mut Runtime<State>, text: &str) {
    let key = match text {
        "esc" => Key::Escape,
        other => Key::Text(other.to_owned()),
    };
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.frame(0.0);
}

fn read(vault: &Temp, relative: &str) -> String {
    std::fs::read_to_string(vault.0.join(relative)).unwrap_or_default()
}

fn two_cards() -> Temp {
    let vault = Temp::new("two");
    std::fs::write(
        vault.0.join("Locks.md"),
        "#flashcards\n\nMutex :: A lock\nSemaphore :: A counter\n",
    )
    .unwrap();
    vault
}

#[test]
fn a_session_reviews_every_card_and_logs_each_rating() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    assert!(rt.find("study:modal").is_some());

    press(&mut rt, "3");
    assert!(
        read(&vault, ".app/study/reviews.jsonl").is_empty(),
        "rating before the reveal is ignored"
    );
    press(&mut rt, " ");
    assert!(rt.find("study:back").is_some());
    press(&mut rt, "3");
    press(&mut rt, " ");
    press(&mut rt, "1");

    assert!(rt.find("study:summary").is_some());
    let log = read(&vault, ".app/study/reviews.jsonl");
    assert_eq!(log.lines().count(), 2);
    assert!(log.contains("\"rating\":3") && log.contains("\"rating\":1"));
    press(&mut rt, "esc");
    assert!(!rt.state.study.is_open());

    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    assert!(
        rt.find("study:empty").is_some(),
        "both cards are scheduled for later"
    );
}

#[test]
fn a_vault_without_cards_shows_the_empty_state() {
    let vault = Temp::new("none");
    std::fs::write(vault.0.join("Plain.md"), "No cards\n").unwrap();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    assert!(rt.find("study:empty").is_some());
    press(&mut rt, "esc");
    assert!(!rt.state.study.is_open());
}

#[test]
fn a_note_edited_mid_session_updates_or_drops_its_cards() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    let Some(Overlay::Card(card)) = &rt.state.study.overlay else {
        panic!("cards are due");
    };
    let next = card.cards[1].back.clone();
    let edited = read(&vault, "Locks.md").replace(&next, "A permit counter");
    std::fs::write(vault.0.join("Locks.md"), edited).unwrap();
    press(&mut rt, " ");
    press(&mut rt, "3");
    let Some(Overlay::Card(card)) = &rt.state.study.overlay else {
        panic!("a card is still due");
    };
    assert_eq!(card.current().unwrap().back, "A permit counter");

    std::fs::remove_file(vault.0.join("Locks.md")).unwrap();
    press(&mut rt, " ");
    press(&mut rt, "2");
    assert!(
        rt.find("study:summary").is_some(),
        "the session ends without panicking"
    );
}

#[test]
fn the_session_resumes_with_the_cards_left() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    press(&mut rt, " ");
    press(&mut rt, "4");
    press(&mut rt, "esc");

    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    let Some(Overlay::Card(card)) = &rt.state.study.overlay else {
        panic!("one card is left");
    };
    assert_eq!(card.cards.len(), 1);
}

#[test]
fn the_commands_and_the_due_count_are_in_the_palette() {
    let vault = two_cards();
    let mut rt = session(&vault);
    for id in ["study:note", "study:vault", "study:due"] {
        assert!(rt.state.command(id).is_some(), "{id}");
    }
    crate::commands::run(&mut rt.state, "study:due", &mut rune::Tx::default());
    rt.frame(0.0);
    assert_eq!(rt.state.notice.as_deref(), Some("0 due, 2 new, 0 later"));
    assert!(
        !read(&vault, "Locks.md").contains('^'),
        "counting never edits notes"
    );
}

#[test]
fn a_rating_is_in_the_log_before_the_next_card_even_with_a_background_worker() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    rt.state.study.inline = false;
    for _ in 0..2 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !matches!(&rt.state.study.overlay, Some(Overlay::Card(card)) if card.confirmed) {
            assert!(
                std::time::Instant::now() < deadline,
                "the card is confirmed"
            );
            rt.state.drain_study(0.0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        rt.state.reveal_card();
        rt.state.rate_card(Rating::Good, 0.0);
    }
    // Nothing waits for a worker: quitting now loses nothing.
    assert_eq!(read(&vault, ".app/study/reviews.jsonl").lines().count(), 2);
}

#[test]
fn a_card_is_not_rateable_until_its_note_is_read_again() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    rt.state.study.inline = false;
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);

    // The refresh is queued but unread, and the note is gone: a fast key must not rate it.
    std::fs::remove_file(vault.0.join("Locks.md")).unwrap();
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    assert_eq!(read(&vault, ".app/study/reviews.jsonl").lines().count(), 1);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while matches!(rt.state.study.overlay, Some(Overlay::Card(_))) {
        assert!(std::time::Instant::now() < deadline, "the refresh arrives");
        rt.state.drain_study(0.0);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(matches!(rt.state.study.overlay, Some(Overlay::Summary(_))));
    assert_eq!(read(&vault, ".app/study/reviews.jsonl").lines().count(), 1);
}
