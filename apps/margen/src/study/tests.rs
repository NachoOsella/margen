//! Session behavior through the real view, with the worker running inline.

use std::path::PathBuf;

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::*;
use std::sync::Arc;

use core_review::Exam;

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
    rt.frame(0.0);
    let Some(Overlay::Card(card)) = &rt.state.study.overlay else {
        panic!("a card is still due");
    };
    assert_eq!(card.current().unwrap().back, "A permit counter");

    std::fs::remove_file(vault.0.join("Locks.md")).unwrap();
    press(&mut rt, " ");
    press(&mut rt, "2");
    rt.frame(0.0);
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

fn wait_until(rt: &mut Runtime<State>, mut done: impl FnMut(&Runtime<State>) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !done(rt) {
        assert!(std::time::Instant::now() < deadline, "the worker answers");
        rt.state.drain_study(0.0);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn card(rt: &Runtime<State>) -> &Session {
    match &rt.state.study.overlay {
        Some(Overlay::Card(session)) => session,
        _ => panic!("a card is shown"),
    }
}

/// Starts a session whose jobs run on the real worker thread.
fn threaded(vault: &Temp) -> Runtime<State> {
    let mut rt = session(vault);
    rt.state.study.inline = false;
    rt.state.start_study(Scope::Vault);
    wait_until(&mut rt, card_confirmed);
    rt
}

fn card_confirmed(rt: &Runtime<State>) -> bool {
    matches!(&rt.state.study.overlay, Some(Overlay::Card(card)) if card.confirmed)
}

fn log_lines(vault: &Temp) -> usize {
    read(vault, ".app/study/reviews.jsonl").lines().count()
}

#[test]
fn a_rating_waits_for_the_worker_and_blocks_a_second_rating_but_not_escape() {
    let vault = two_cards();
    let mut rt = threaded(&vault);
    let hold = Arc::clone(&rt.state.study.hold);
    let stalled = hold.lock().unwrap();

    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    assert_eq!(card(&rt).index, 0, "the card stays until the write lands");
    assert!(rt.state.study.current_pending().is_some());
    rt.frame(0.0);
    assert!(rt.find("study:saving").is_some());
    rt.state.rate_card(Rating::Again, 0.0);
    assert_eq!(rt.state.study.in_flight, 1, "a second rating is ignored");

    drop(stalled);
    wait_until(
        &mut rt,
        |rt| matches!(&rt.state.study.overlay, Some(Overlay::Card(c)) if c.index == 1),
    );
    assert_eq!(log_lines(&vault), 1);

    // Escape closes the overlay while a write is stalled.
    wait_until(&mut rt, card_confirmed);
    let stalled = hold.lock().unwrap();
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    press(&mut rt, "esc");
    assert!(!rt.state.study.is_open());
    drop(stalled);
}

#[test]
fn a_failed_write_keeps_the_card_and_a_retry_saves_it() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    // A folder where the log belongs makes every write fail.
    std::fs::create_dir_all(vault.0.join(".app/study/reviews.jsonl")).unwrap();
    press(&mut rt, " ");
    press(&mut rt, "3");
    assert_eq!(card(&rt).index, 0, "the failed card is not advanced");
    assert_eq!(card(&rt).rated, [0; 4], "and not counted");
    assert!(rt.state.study.save_error.is_some());
    assert!(rt.find("study:retry").is_some());
    press(&mut rt, "2");
    assert_eq!(card(&rt).index, 0, "still on the same card");

    std::fs::remove_dir_all(vault.0.join(".app/study/reviews.jsonl")).unwrap();
    press(&mut rt, "r");
    assert_eq!(card(&rt).index, 1);
    assert_eq!(log_lines(&vault), 1);
    assert!(rt.state.study.save_error.is_none());
}

#[test]
fn quitting_waits_for_a_rating_in_flight() {
    let vault = two_cards();
    let mut rt = threaded(&vault);
    let hold = Arc::clone(&rt.state.study.hold);
    let stalled = hold.lock().unwrap();
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    assert!(
        !rt.state.may_close(Held::Close),
        "the rating is not in the log yet"
    );
    assert_eq!(rt.state.study_close_ready(), None);
    drop(stalled);
    wait_until(&mut rt, |rt| rt.state.study.pending.is_empty());
    assert_eq!(log_lines(&vault), 1);
    assert_eq!(
        rt.state.study_close_ready(),
        Some(Held::Close),
        "the held close completes"
    );
    assert!(rt.state.may_close(Held::Close));
}

#[test]
fn escape_keeps_a_failed_rating_and_quit_reports_it_until_it_is_saved_or_discarded() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    std::fs::create_dir_all(vault.0.join(".app/study/reviews.jsonl")).unwrap();
    press(&mut rt, " ");
    press(&mut rt, "3");
    press(&mut rt, "esc");
    assert!(!rt.state.study.is_open());
    assert_eq!(
        rt.state.study.unsaved(),
        (1, false),
        "the rating outlives the overlay"
    );
    assert!(rt.find("study:unsaved").is_some(), "the bar is visible");

    // Quit is held back while the write keeps failing, and the bar stays.
    assert!(!rt.state.may_close(Held::Close));
    rt.frame(0.0);
    assert!(rt.find("study:unsaved").is_some());
    assert_eq!(rt.state.study_close_ready(), None);

    // Reopening does not clear it, and the fixed log receives it.
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    assert_eq!(rt.state.study.unsaved().0, 1);
    press(&mut rt, "esc");
    std::fs::remove_dir_all(vault.0.join(".app/study/reviews.jsonl")).unwrap();
    rt.state.retry_unsaved();
    rt.frame(0.0);
    assert_eq!(rt.state.study.unsaved().0, 0);
    assert_eq!(log_lines(&vault), 1);
    assert!(rt.find("study:unsaved").is_none());

    // Only the user's discard drops a rating that cannot be written.
    std::fs::remove_file(vault.0.join(".app/study/reviews.jsonl")).unwrap();
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    std::fs::create_dir_all(vault.0.join(".app/study/reviews.jsonl")).unwrap();
    press(&mut rt, " ");
    press(&mut rt, "3");
    assert_eq!(rt.state.study.unsaved().0, 1);
    rt.state.discard_unsaved();
    assert!(rt.state.may_close(Held::Close));
}

#[test]
fn a_macos_quit_waits_for_unsaved_ratings_and_then_quits_rather_than_closing() {
    let vault = two_cards();
    let mut rt = threaded(&vault);
    let hold = Arc::clone(&rt.state.study.hold);
    let stalled = hold.lock().unwrap();
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    assert!(
        !rt.state.may_close(Held::Quit),
        "the quit request is deferred"
    );
    // A window close that arrives meanwhile does not downgrade the held quit.
    assert!(!rt.state.may_close(Held::Close));
    drop(stalled);
    wait_until(&mut rt, |rt| rt.state.study.pending.is_empty());
    assert_eq!(log_lines(&vault), 1);
    assert_eq!(rt.state.study_close_ready(), Some(Held::Quit));
    assert_eq!(rt.state.study_close_ready(), None, "it completes once");
}

#[test]
fn the_last_flush_writes_a_rating_the_worker_has_not_reported() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    std::fs::create_dir_all(vault.0.join(".app/study/reviews.jsonl")).unwrap();
    press(&mut rt, " ");
    press(&mut rt, "3");
    assert_eq!(rt.state.study.unsaved(), (1, false));

    // Still failing: the rating stays in memory with the error.
    rt.state.flush_study_blocking();
    assert_eq!(rt.state.study.unsaved(), (1, false));

    std::fs::remove_dir_all(vault.0.join(".app/study/reviews.jsonl")).unwrap();
    rt.state.flush_study_blocking();
    assert_eq!(rt.state.study.unsaved().0, 0);
    assert_eq!(log_lines(&vault), 1);
    // A second flush, or a late worker write of the same record, adds nothing.
    rt.state.flush_study_blocking();
    assert_eq!(log_lines(&vault), 1);
}

#[test]
fn the_first_card_is_not_rateable_until_its_note_is_read_again() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.study.inline = false;
    rt.state.start_study(Scope::Vault);
    wait_until(&mut rt, |rt| {
        matches!(&rt.state.study.overlay, Some(Overlay::Card(_)))
    });
    assert!(!card(&rt).confirmed);
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    assert!(rt.state.study.current_pending().is_none());
    assert_eq!(log_lines(&vault), 0);
}

#[test]
fn a_card_is_not_rateable_until_its_note_is_read_again() {
    let vault = two_cards();
    let mut rt = threaded(&vault);
    let hold = Arc::clone(&rt.state.study.hold);
    let stalled = hold.lock().unwrap();
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    // The note disappears before the worker can read it again.
    std::fs::remove_file(vault.0.join("Locks.md")).unwrap();
    drop(stalled);

    wait_until(
        &mut rt,
        |rt| matches!(&rt.state.study.overlay, Some(Overlay::Card(c)) if c.index == 1),
    );
    // The save is confirmed and the refresh is queued but not applied: a fast key does nothing.
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    assert_eq!(rt.state.study.in_flight, 0);

    wait_until(&mut rt, |rt| {
        matches!(rt.state.study.overlay, Some(Overlay::Summary(_)))
    });
    assert_eq!(log_lines(&vault), 1);
}

fn log_text(vault: &Temp) -> String {
    read(vault, ".app/study/reviews.jsonl")
}

#[test]
fn a_quick_review_counts_ratings_without_writing_the_log() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state
        .start_session(Scope::Note("Locks.md".to_owned()), Mode::Quick);
    rt.frame(0.0);
    assert!(rt.find("study:mode").is_some());
    for rating in ["1", "4"] {
        press(&mut rt, " ");
        press(&mut rt, rating);
    }
    assert!(rt.find("study:summary").is_some());
    assert!(rt.find("study:unscheduled").is_some());
    let Some(Overlay::Summary(summary)) = &rt.state.study.overlay else {
        panic!("the summary is shown");
    };
    assert_eq!(summary.rated, [1, 0, 0, 1]);
    assert!(log_text(&vault).is_empty(), "the schedule is untouched");
    assert_eq!(rt.state.study.unsaved().0, 0);
    assert!(!vault.0.join(".app/study/reviews.jsonl").exists());
}

#[test]
fn a_mock_exam_reports_results_by_note_and_ends_when_time_is_up() {
    let vault = two_cards();
    std::fs::write(vault.0.join("Other.md"), "#flashcards\n\nLatch :: A gate\n").unwrap();
    let mut rt = session(&vault);
    rt.update(|state, _| state.start_session(Scope::Vault, Mode::Mock));
    rt.frame(0.0);
    rt.state.drain_study(1.0);
    assert_eq!(
        card(&rt).remaining,
        Some(179),
        "three cards, one minute each"
    );
    rt.frame(0.0);
    assert!(rt.find("study:timer").is_some());
    let first_note = card(&rt).current().unwrap().note.clone();
    press(&mut rt, " ");
    press(&mut rt, "1");
    press(&mut rt, " ");
    press(&mut rt, "3");

    // The clock passes the deadline with one card unanswered.
    rt.update(|state, _| {
        state.drain_study(500.0);
    });
    rt.frame(0.0);
    assert!(rt.find("study:time-up").is_some());
    let Some(Overlay::Summary(summary)) = &rt.state.study.overlay else {
        panic!("the time limit ends the exam");
    };
    assert!(summary.timed_out);
    assert_eq!(summary.unanswered, 1);
    let asked: usize = summary.results.iter().map(|(_, _, asked)| asked).sum();
    let right: usize = summary.results.iter().map(|(_, right, _)| right).sum();
    assert_eq!((right, asked), (1, 2));
    assert!(
        summary
            .results
            .iter()
            .any(|(note, _, _)| *note == first_note)
    );
    assert!(
        log_text(&vault).is_empty(),
        "a mock exam never changes the schedule"
    );
}

#[test]
fn the_planner_adds_lists_and_removes_exams() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    assert!(rt.find("study:planner").is_some());
    assert!(rt.find("study:stats").is_some());

    // An invalid form keeps its text and says why.
    rt.state.study.planner.name = TextEdit::new("Midterm");
    rt.state.study.planner.date = TextEdit::new("next week");
    rt.state.study.planner.subject = TextEdit::new("Locks.md");
    rt.update(|state, _| state.add_exam());
    rt.frame(0.0);
    assert!(rt.find("study:planner-error").is_some());
    assert_eq!(rt.state.study.planner.name.text, "Midterm");

    rt.state.study.planner.date = TextEdit::new("2999-01-01");
    rt.update(|state, _| state.add_exam());
    rt.frame(0.0);
    let exams = || {
        let text = read(&vault, ".app/study/exams.jsonl");
        Exam::parse_all(&text)
    };
    let [exam] = &exams()[..] else {
        panic!("one exam is recorded");
    };
    assert_eq!(exam.name, "Midterm");
    assert!(
        rt.state.study.planner.name.text.is_empty(),
        "the form clears"
    );
    assert!(rt.find(&format!("study:exam:{}", exam.id)).is_some());

    // Reviewing the exam opens a session over its scope.
    let id = exam.id.clone();
    rt.update(|state, _| state.start_study(Scope::Exam(exam.clone())));
    rt.frame(0.0);
    assert_eq!(card(&rt).cards.len(), 2);

    rt.state.open_planner();
    rt.update(|state, _| state.remove_exam(&id));
    rt.frame(0.0);
    assert!(exams().is_empty());
    assert!(rt.find(&format!("study:exam:{id}")).is_none());
    assert_eq!(read(&vault, "Locks.md").matches('^').count(), 0);
}

#[test]
fn the_subject_filter_starts_a_session_over_matching_notes() {
    let vault = two_cards();
    std::fs::create_dir_all(vault.0.join("Bio")).unwrap();
    std::fs::write(
        vault.0.join("Bio/Cells.md"),
        "#flashcards\n\nCell :: Unit\n",
    )
    .unwrap();
    let mut rt = session(&vault);
    rt.state.open_planner();
    rt.state.study_filter(Mode::Review);
    assert!(
        rt.state.study.planner.error.is_some(),
        "an empty filter is refused"
    );
    rt.state.study.planner.filter = TextEdit::new("Bio/");
    rt.update(|state, _| state.study_filter(Mode::Quick));
    rt.frame(0.0);
    let session = card(&rt);
    assert_eq!(session.mode, Mode::Quick);
    assert_eq!(session.cards.len(), 1);
    assert_eq!(session.cards[0].note, "Bio/Cells.md");
}

#[test]
fn opening_the_source_closes_the_session_and_lands_on_the_card() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state
        .start_session(Scope::Note("Locks.md".to_owned()), Mode::Quick);
    rt.frame(0.0);
    press(&mut rt, " ");
    press(&mut rt, "3");
    assert_eq!(card(&rt).current().unwrap().line, 3);
    press(&mut rt, "o");
    assert!(!rt.state.study.is_open());
    assert_eq!(rt.state.active_path(), Some("Locks.md"));
}

#[test]
fn the_planner_keeps_typing_keys_from_rating_shortcuts() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    press(&mut rt, "o");
    assert!(matches!(rt.state.study.overlay, Some(Overlay::Planner)));
    press(&mut rt, "esc");
    assert!(!rt.state.study.is_open());
}
