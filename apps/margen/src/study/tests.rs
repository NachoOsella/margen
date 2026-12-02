//! Session behavior through the real view, with the worker running inline.

use std::path::PathBuf;

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::store;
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

fn click(rt: &mut Runtime<State>, key: &str) {
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing button {key}"))
        .rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.0);
}

fn read(vault: &Temp, relative: &str) -> String {
    std::fs::read_to_string(vault.0.join(relative)).unwrap_or_default()
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|element| element.text.clone())
        .collect()
}

fn count_keys(rt: &Runtime<State>, prefix: &str) -> usize {
    rt.elements()
        .iter()
        .filter(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with(prefix))
        })
        .count()
}

/// A vault with three cards, a reviewed history and an exam that prioritizes one note, so every
/// progress section has something to draw.
fn seeded() -> Temp {
    let vault = Temp::new("analytics");
    std::fs::create_dir_all(vault.0.join("Bio")).unwrap();
    std::fs::write(
        vault.0.join("Bio/Cells.md"),
        "#flashcards\n\nCell :: Unit\nWall :: Membrane\n",
    )
    .unwrap();
    std::fs::write(vault.0.join("Root.md"), "#flashcards\n\nRoot :: Card\n").unwrap();
    let now = now();
    let loaded = store::load_with_config(
        &vault.0,
        &Scope::Vault,
        Mode::Review,
        now,
        &core_review::QueueConfig::default(),
        true,
        &core_config::Study::default(),
    )
    .unwrap();
    let key = |front: &str| {
        loaded
            .cards
            .iter()
            .find(|card| card.front == front)
            .expect("the card was loaded")
            .key
            .clone()
    };
    for (front, rating, days) in [
        ("Cell", Rating::Good, 2),
        ("Cell", Rating::Again, 1),
        ("Root", Rating::Good, 40),
    ] {
        let record =
            store::record(&key(front), rating, now - time::Duration::days(days), 0).unwrap();
        store::append_review(&vault.0, record).unwrap();
    }
    let exam = Exam {
        id: "midterm".to_owned(),
        name: "Networks midterm".to_owned(),
        date: now.date() + time::Duration::days(20),
        subject: core_review::Subject::parse("Bio/"),
        priority_notes: Vec::new(),
    }
    .with_priority_notes(["Bio/Cells.md"]);
    store::append_exam_line(&vault.0, exam.to_jsonl()).unwrap();
    vault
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
fn previews_survive_refresh_and_skipping_an_unrated_card_does_not_write() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    let first = card(&rt).current().unwrap().key.clone();
    press(&mut rt, " ");
    assert_eq!(count_keys(&rt, "study:rate-interval:"), 4);
    assert_eq!(card(&rt).current().unwrap().intervals, Some([1, 1, 3, 16]));
    press(&mut rt, "s");
    let session = card(&rt);
    assert_eq!(session.index, 0);
    assert_ne!(session.current().unwrap().key, first);
    assert_eq!(session.cards[1].key, first);
    assert!(!session.revealed);
    assert_eq!(session.rated, [0; 4]);
    assert!(log_text(&vault).is_empty());

    click(&mut rt, "study:skip");
    assert_eq!(card(&rt).current().unwrap().key, first);
    assert!(log_text(&vault).is_empty());
    press(&mut rt, " ");
    press(&mut rt, "3");
    assert!(
        rt.find("study:skip").is_none(),
        "the last card cannot be deferred"
    );
    press(&mut rt, " ");
    press(&mut rt, "3");
    assert!(rt.find("study:open-planner").is_some());
    click(&mut rt, "study:retry-quick");
    assert_eq!(card(&rt).scope, Scope::Vault);
    assert_eq!(card(&rt).mode, Mode::Quick);
    press(&mut rt, " ");
    assert_eq!(count_keys(&rt, "study:rate-interval:"), 0);
}

#[test]
fn a_vault_without_cards_shows_the_empty_state() {
    let vault = Temp::new("none");
    std::fs::write(vault.0.join("Plain.md"), "No cards\n").unwrap();
    let mut rt = session(&vault);
    rt.state.start_study(Scope::Vault);
    rt.frame(0.0);
    assert!(rt.find("study:empty").is_some());
    click(&mut rt, "study:open-planner");
    assert!(rt.find("study:start-vault").is_some());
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
    assert!(rt.find("study:skip").is_none());
    let saving = card(&rt).current().unwrap().key.clone();
    press(&mut rt, "s");
    assert_eq!(card(&rt).current().unwrap().key, saving);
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
    // The worker has not answered yet: there is no card, so a key changes nothing.
    assert!(matches!(rt.state.study.overlay, Some(Overlay::Loading(_))));
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    assert!(rt.state.study.current_pending().is_none());
    assert_eq!(log_lines(&vault), 0);

    // Once its note has been read again, the card takes a rating.
    wait_until(&mut rt, card_confirmed);
    rt.state.reveal_card();
    rt.state.rate_card(Rating::Good, 0.0);
    assert_eq!(rt.state.study.in_flight, 1);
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

    wait_until(&mut rt, |rt| {
        // The refresh may land with the save, so the note's cards are either gone already or
        // still the snapshot the session holds.
        matches!(&rt.state.study.overlay, Some(Overlay::Card(c)) if c.index == 1)
            || matches!(&rt.state.study.overlay, Some(Overlay::Summary(_)))
    });
    // A key that arrives before the next note is read does nothing.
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
fn editing_an_exam_appends_the_replacement_under_the_existing_id() {
    let vault = seeded();
    let original = read(&vault, core_review::EXAMS_PATH);
    let mut rt = session(&vault);
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    click(&mut rt, "study:exam-edit:midterm");
    assert_eq!(rt.state.study.planner.name.text, "Networks midterm");
    assert_eq!(rt.state.study.planner.subject.text, "Bio/");
    assert_eq!(rt.state.study.planner.priority.text, "Bio/Cells.md");
    assert!(rt.find("study:exam-cancel").is_some());
    rt.update(|state, _| state.cancel_edit_exam());
    rt.frame(0.0);
    assert!(rt.find("study:exam-cancel").is_none());
    assert_eq!(read(&vault, core_review::EXAMS_PATH), original);

    rt.update(|state, _| state.begin_edit_exam("midterm"));
    rt.state.study.planner.name = TextEdit::new("Updated midterm");
    rt.update(|state, _| state.add_exam());
    rt.frame(0.0);
    assert!(rt.state.study.planner.editing_id.is_none());
    let log = read(&vault, core_review::EXAMS_PATH);
    assert!(log.starts_with(&original));
    assert_eq!(log.lines().count(), 2);
    let exams = Exam::parse_all(&log);
    assert_eq!(exams.len(), 1);
    assert_eq!(exams[0].id, "midterm");
    assert_eq!(exams[0].name, "Updated midterm");
    assert_eq!(exams[0].priority_notes, ["Bio/Cells.md"]);
}

#[test]
fn the_hub_starts_deck_reviews_and_opens_weak_notes() {
    let vault = seeded();
    let mut rt = session(&vault);
    let open_hub = |rt: &mut Runtime<State>| {
        rt.update(|state, _| state.open_planner());
        rt.frame(0.0);
    };
    open_hub(&mut rt);
    assert!(rt.find("study:decks").is_some());
    assert_eq!(count_keys(&rt, "study:deck-review:"), 2);
    assert_eq!(count_keys(&rt, "study:deck-quick:"), 2);
    rt.update(|_, tx| tx.scroll_into_view_in("study:body", "study:decks"));
    rt.frame(0.0);
    click(&mut rt, "study:deck-review:Bio/");
    assert_eq!(card(&rt).mode, Mode::Review);
    assert!(
        card(&rt)
            .cards
            .iter()
            .all(|card| card.note == "Bio/Cells.md")
    );

    let show_weak_notes = |rt: &mut Runtime<State>| {
        open_hub(rt);
        rt.update(|_, tx| tx.scroll_to_instant("study:body", 0.0, 10_000.0));
        rt.frame(0.0);
    };
    show_weak_notes(&mut rt);
    click(&mut rt, "study:failed-review:Bio/Cells.md");
    assert_eq!(card(&rt).mode, Mode::Quick);
    assert_eq!(card(&rt).scope, Scope::Note("Bio/Cells.md".into()));
    show_weak_notes(&mut rt);
    click(&mut rt, "study:failed-open:Bio/Cells.md");
    assert!(!rt.state.study.is_open());
    assert_eq!(rt.state.active_path(), Some("Bio/Cells.md"));
}

#[test]
fn the_flashcards_inspector_starts_either_session_for_the_active_note() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.state.open_sync("Locks.md").unwrap();
    rt.update(|state, tx| {
        crate::commands::run(state, "study:flashcards-panel", tx);
    });
    rt.frame(0.0);
    for (key, mode) in [
        ("right-flashcards-review", Mode::Review),
        ("right-flashcards-quick", Mode::Quick),
    ] {
        click(&mut rt, key);
        assert_eq!(card(&rt).mode, mode);
        assert_eq!(card(&rt).scope, Scope::Note("Locks.md".into()));
        press(&mut rt, "esc");
    }
    assert!(log_text(&vault).is_empty());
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

#[test]
fn the_planner_draws_the_activity_retention_and_forecast() {
    let vault = seeded();
    let mut rt = session(&vault);
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);

    assert!(rt.find("study:heatmap").is_some());
    assert_eq!(count_keys(&rt, "study:heatmap-day:"), 84, "twelve weeks");
    assert!(rt.find("study:retention-row:Bio").is_some());
    assert!(
        rt.find("study:retention-row:Networks midterm").is_some(),
        "the exam names a subject too"
    );
    assert_eq!(count_keys(&rt, "study:forecast-day:"), 30);
    assert!(
        rt.find("study:forecast-overdue").is_some(),
        "the card from forty days ago is overdue"
    );

    let texts = texts(&rt);
    assert!(
        texts.iter().any(|text| text == "3 reviews in 12 weeks"),
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == "50%"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "1 due in 30 days"));
    assert!(texts.iter().any(|text| text.starts_with("Peak 2 on")));
    assert!(texts.iter().any(|text| text == "1 overdue"));

    // The day with reviews is shaded; a quiet day stays in the recessed track.
    let cells: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("study:heatmap-day:"))
        })
        .collect();
    let labelled = |label: &str| {
        cells
            .iter()
            .find(|cell| {
                cell.label
                    .as_deref()
                    .is_some_and(|known| known.contains(label))
            })
            .unwrap_or_else(|| panic!("a cell labelled {label}"))
    };
    let reviewed = labelled(": 1 review");
    let quiet = labelled(": 0 reviews");
    assert_eq!(reviewed.rect[3], 16.0, "the grid rows share one height");
    assert!(reviewed.radius > 0.0);
    assert_ne!(reviewed.fill, quiet.fill, "the tiers differ");

    // The forecast bars reach the day they describe and the chart stays inside the panel.
    let (first, _) = rt.presented("study:forecast-day:0").expect("the first bar");
    let (last, _) = rt.presented("study:forecast-day:29").expect("the last bar");
    assert!(first[0] < last[0], "time runs left to right");
    assert!(first[3] > 0.0 && last[3] > 0.0);
    // The exam twenty days out falls inside the window, outside its final week.
    assert!(
        rt.find("study:forecast-exam:midterm").is_some(),
        "the exam marks its day under the forecast"
    );
    assert!(rt.find("study:exam-final-week:midterm").is_none());
}

#[test]
fn the_retention_table_keeps_the_reviewed_subjects_and_counts_the_rest() {
    let vault = Temp::new("many-subjects");
    for index in 0..10 {
        let folder = format!("S{index}");
        std::fs::create_dir_all(vault.0.join(&folder)).unwrap();
        std::fs::write(
            vault.0.join(format!("{folder}/Card.md")),
            "#flashcards\n\nQ :: A\n",
        )
        .unwrap();
    }
    let mut rt = session(&vault);
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    assert_eq!(
        count_keys(&rt, "study:retention-row:"),
        8,
        "the table stays compact"
    );
    assert!(
        texts(&rt).iter().any(|text| text == "and 2 more"),
        "the rest is counted"
    );
}

#[test]
fn the_planner_saves_priority_notes_and_marks_the_exam() {
    let vault = two_cards();
    let mut rt = session(&vault);
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    rt.state.study.planner.name = TextEdit::new("Midterm");
    rt.state.study.planner.date = TextEdit::new("2999-01-01");
    rt.state.study.planner.subject = TextEdit::new("Locks.md");
    rt.state.study.planner.priority = TextEdit::new(" ./Locks.md , Locks.md,, Notes/Gone.md ");
    rt.update(|state, _| state.add_exam());
    rt.frame(0.0);

    let exams = Exam::parse_all(&read(&vault, ".app/study/exams.jsonl"));
    let [exam] = &exams[..] else {
        panic!("one exam is recorded");
    };
    assert_eq!(exam.priority_notes, ["Locks.md", "Notes/Gone.md"]);
    assert!(
        rt.find(&format!("study:exam-priority:{}", exam.id))
            .is_some(),
        "the row carries the count badge"
    );
    assert!(
        texts(&rt).iter().any(|text| text == "2 priority notes"),
        "the badge reads in the planner"
    );
    assert!(rt.state.study.planner.priority.text.is_empty());
}

#[test]
fn the_progress_sections_read_in_spanish_and_english() {
    let vault = seeded();
    let mut rt = session(&vault);
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    let english = texts(&rt);
    for label in [
        "Progress",
        "Activity",
        "Retention by subject",
        "30-day workload",
        "1 priority note",
    ] {
        assert!(
            english.iter().any(|text| text == label),
            "{label} in {english:?}"
        );
    }
    let priority_field = |rt: &Runtime<State>| {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("study:exam-priority"))
            .expect("the priority field")
            .label
    };
    assert_eq!(priority_field(&rt).as_deref(), Some("Priority notes"));

    rt.state.settings.config.general.language = core_config::Language::Es;
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    let spanish = texts(&rt);
    for label in [
        "Progreso",
        "Actividad",
        "Retención por materia",
        "Carga de 30 días",
        "1 nota prioritaria",
    ] {
        assert!(
            spanish.iter().any(|text| text == label),
            "{label} in {spanish:?}"
        );
    }
    assert_eq!(priority_field(&rt).as_deref(), Some("Notas prioritarias"));
    assert!(
        spanish.iter().any(|text| text == "3 repasos en 12 semanas"),
        "{spanish:?}"
    );
    assert!(
        spanish.iter().any(|text| text == "1 atrasada"),
        "{spanish:?}"
    );
    rt.state.settings.config.general.language = core_config::Language::En;
    rt.frame(0.0);
}

#[test]
fn study_calendar_toggles_shifts_months_and_maps_exams() {
    let vault = Temp::new("calendar");
    std::fs::write(
        vault.0.join("Bio.md"),
        "#flashcards\n\nCell powerhouse? :: Mitochondria\n",
    )
    .unwrap();
    let exam_date = core_review::parse_date("2026-06-15").unwrap();
    let exam = core_review::Exam {
        id: "e-cal".to_owned(),
        name: "Bio Final".to_owned(),
        date: exam_date,
        subject: core_review::Subject::parse("Bio.md"),
        priority_notes: Vec::new(),
    };
    let study_dir = vault.0.join(".app/study");
    std::fs::create_dir_all(&study_dir).unwrap();
    std::fs::write(
        vault.0.join(core_review::EXAMS_PATH),
        format!("{}\n", exam.to_jsonl()),
    )
    .unwrap();

    let mut state = State::open(vec![vault.0.clone()], true);
    state.open_planner();
    state.drain_study(0.0);
    let today = state.study.calendar_today;
    assert!(!state.study.calendar_open);
    state.study.toggle_calendar();
    assert!(state.study.calendar_open);

    state.study.calendar_year = 2026;
    state.study.calendar_month = 5;
    state.study.shift_calendar_month(1);
    assert_eq!(
        (state.study.calendar_year, state.study.calendar_month),
        (2026, 6)
    );

    let model = state.study.calendar_month_model().expect("calendar model");
    assert_eq!((model.year, model.month), (2026, 6));
    let cell = model
        .days
        .iter()
        .find(|day| day.date == exam_date)
        .expect("exam date cell present");
    assert_eq!(cell.exams.len(), 1);
    assert_eq!(cell.exams[0].name, "Bio Final");
    assert_eq!(cell.exams[0].days_until, (exam_date - today).whole_days());
}
