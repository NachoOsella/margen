//! The study session: flashcards from a note, a subject, an exam or the whole vault, reviewed in
//! an overlay, and the planner that lists exams and study progress.
//!
//! A session runs in one of three modes (see [`Mode`]). A review appends every rating to the log.
//! A quick review and a mock exam only count ratings in memory, so they never change a schedule;
//! a mock exam also has a time limit and reports results by note.
//!
//! Cards come from `core-study` and the schedule from `core-review`; [`store`] moves the bytes.
//! Loading cards, re-reading a note and appending a rating to `.app/study/reviews.jsonl` run on
//! one worker thread, so the UI thread never waits for the disk, not even on a stalled network
//! vault. A rating does not advance the session: the card shows as saving and takes no further
//! rating until the worker confirms the write. A failed write keeps the card on screen with the
//! error and a retry. A rating that is not in the log lives in `Study::pending`, outside the
//! overlay: closing the overlay keeps it, the unsaved bar stays on screen, and starting a session
//! retries it. Closing the window is held back while any rating is unsaved (the bar offers retry
//! and discard) and completes by itself once the log holds them. Headless runs execute the worker
//! jobs inline so a snapshot is deterministic.
//!
//! The review log is private data. Nothing here logs card text, ratings or the log's contents.

pub mod rich;
pub(crate) mod store;
pub mod strings;
mod view;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use core_review::{Exam, QueueConfig, Rating, Record, Subject, format_date, parse_date};
use rune::{Key, KeyEvent, TextEdit, Tx, Waker};
use time::OffsetDateTime;

use crate::commands::Command;
use crate::i18n::{self, Msg};
use crate::{LineTarget, State};
pub use store::{CardView, ExamRow, Loaded, Mode, Overview, Scope};
pub use view::{unsaved_bar, view};

/// The palette command behind `e` in a session.
pub const EXPLAIN_CARD: &str = "ai:explain-card";

/// The ratings in key order: `1` through `4`.
const RATINGS: [Rating; 4] = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];

enum Job {
    Load {
        root: PathBuf,
        scope: Scope,
        mode: Mode,
        study: core_config::Study,
        generation: u64,
        purpose: Purpose,
    },
    Overview {
        root: PathBuf,
        study: core_config::Study,
        generation: u64,
    },
    /// Appends one line to the exam file.
    SaveExam {
        root: PathBuf,
        line: String,
    },
    Refresh {
        root: PathBuf,
        note: String,
        generation: u64,
    },
    Append {
        root: PathBuf,
        record: Record,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// Start a session from the result.
    Session,
    /// Only report how many cards are due. The notes are not modified.
    Count,
}

enum Message {
    Loaded {
        generation: u64,
        purpose: Purpose,
        scope: Scope,
        mode: Mode,
        result: Result<Loaded, String>,
    },
    Overview {
        generation: u64,
        result: Box<Result<Overview, String>>,
    },
    ExamSaved {
        result: Result<(), String>,
    },
    Refreshed {
        generation: u64,
        note: String,
        result: Result<Vec<CardView>, String>,
    },
    Saved {
        /// The review id of the record that was written.
        review: String,
        result: Result<(), String>,
    },
}

#[derive(Default)]
struct Inbox {
    messages: Vec<Message>,
    waker: Option<Waker>,
}

fn now() -> OffsetDateTime {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    OffsetDateTime::from_unix_timestamp(i64::try_from(seconds).unwrap_or(i64::MAX))
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

fn run(job: Job) -> Message {
    match job {
        Job::Load {
            root,
            scope,
            mode,
            study,
            generation,
            purpose,
        } => {
            let write_ids = purpose == Purpose::Session;
            let config = QueueConfig::default();
            let result =
                store::load_with_config(&root, &scope, mode, now(), &config, write_ids, &study);
            Message::Loaded {
                generation,
                purpose,
                scope,
                mode,
                result,
            }
        }
        Job::Overview {
            root,
            study,
            generation,
        } => Message::Overview {
            generation,
            result: Box::new(store::overview_with_config(&root, now(), &study)),
        },
        Job::SaveExam { root, line } => Message::ExamSaved {
            result: store::append_exam_line(&root, line),
        },
        Job::Refresh {
            root,
            note,
            generation,
        } => Message::Refreshed {
            generation,
            result: store::refresh_note(&root, &note),
            note,
        },
        Job::Append { root, record } => Message::Saved {
            review: review_id(&record),
            result: store::append_review(&root, record),
        },
    }
}

/// The overlay's content.
pub enum Overlay {
    Loading(Scope),
    Empty {
        scope: Scope,
        later: usize,
        skipped: usize,
    },
    Error(String),
    Card(Box<Session>),
    Summary(Summary),
    /// Exams, progress and the subject filter.
    Planner,
}

pub struct Session {
    pub scope: Scope,
    pub mode: Mode,
    pub cards: Vec<CardView>,
    pub index: usize,
    pub revealed: bool,
    /// Whether the current card was read from its note after the session reached it. A card is
    /// not rateable before that, so a rating never lands on a card that was just deleted.
    confirmed: bool,
    /// Clock reading when the current card appeared, in seconds.
    shown_at: f64,
    pub rated: [usize; 4],
    /// Cards removed because their note changed during the session.
    pub dropped: usize,
    pub skipped: usize,
    /// When a mock exam ends, on the clock `drain_study` gets.
    deadline: Option<f64>,
    /// Whole seconds a mock exam has left, as last shown.
    pub remaining: Option<u64>,
    /// Mock exam answers by note: correct, then asked.
    results: BTreeMap<String, (usize, usize)>,
    /// The card last rated Again, so "Explain with AI" still reaches it after the session moved
    /// on to the next card.
    pub last_failed: Option<CardView>,
}

/// A rating that is not in the log yet. It lives in `Study::pending`, not in the session, so
/// closing the overlay neither drops it nor hides a failure.
pub struct Pending {
    record: Record,
    rating: Rating,
    /// The session generation that rated it. Only that session advances when it is written.
    generation: u64,
    /// Why the last write failed. `None` while the worker is still writing.
    pub failed: Option<String>,
}

fn review_id(record: &Record) -> String {
    record.review_id().unwrap_or_default().to_owned()
}

impl Session {
    pub fn current(&self) -> Option<&CardView> {
        self.cards.get(self.index)
    }

    fn summary(&self) -> Summary {
        let unanswered = if self.mode == Mode::Mock {
            self.cards.len().saturating_sub(self.index)
        } else {
            0
        };
        Summary {
            scope: self.scope.clone(),
            mode: self.mode,
            rated: self.rated,
            dropped: self.dropped,
            results: self
                .results
                .iter()
                .map(|(note, (right, asked))| (note.clone(), *right, *asked))
                .collect(),
            unanswered,
            timed_out: self.remaining == Some(0),
        }
    }
}

#[derive(Clone)]
pub struct Summary {
    pub scope: Scope,
    pub mode: Mode,
    pub rated: [usize; 4],
    pub dropped: usize,
    /// Mock exam results by note: the note, correct answers and questions asked.
    pub results: Vec<(String, usize, usize)>,
    /// Mock exam questions left when the time ran out or the exam ended.
    pub unanswered: usize,
    pub timed_out: bool,
}

/// The planner's forms and what the worker last reported.
#[derive(Default)]
pub struct Planner {
    pub overview: Option<Result<Overview, String>>,
    pub editing_id: Option<String>,
    pub name: TextEdit,
    pub date: TextEdit,
    pub subject: TextEdit,
    /// Comma-separated notes whose cards the exam shows first.
    pub priority: TextEdit,
    /// Folders, `#tags` and notes to review or quick-review now.
    pub filter: TextEdit,
    pub error: Option<String>,
    /// An exam line the worker is writing.
    saving: bool,
}

impl Summary {
    pub fn total(&self) -> usize {
        self.rated.iter().sum()
    }
}

/// What the user asked for while ratings were unsaved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// Close the window: its close button, Alt+F4 or Cmd+W.
    Close,
    /// Quit the app: macOS Cmd+Q, the Dock, logout or shutdown.
    Quit,
}

pub struct Study {
    pub overlay: Option<Overlay>,
    pub planner: Planner,
    pub calendar_open: bool,
    pub calendar_year: i32,
    pub calendar_month: u8,
    pub calendar_today: time::Date,
    /// The last write error, shown on the card.
    pub save_error: Option<String>,
    /// Ratings not yet in the log, oldest first. Cleared only by a successful write or by
    /// `discard_unsaved`.
    pending: Vec<Pending>,
    /// A close or quit is waiting for `pending` to empty.
    close_when_saved: Option<Held>,
    inbox: Arc<Mutex<Inbox>>,
    jobs: Option<mpsc::Sender<Job>>,
    /// Bumped when a session starts or closes, so a late result for an old one is ignored.
    generation: u64,
    /// Run jobs on the calling thread: headless snapshots and tests.
    inline: bool,
    /// Writes handed to the worker that have not come back.
    in_flight: usize,
    /// Held by a test to keep the worker from starting its next job.
    #[cfg(test)]
    hold: Arc<Mutex<()>>,
}

impl Default for Study {
    fn default() -> Self {
        let fallback_today =
            time::Date::from_calendar_date(2026, time::Month::January, 1).expect("valid date");
        Self {
            overlay: None,
            planner: Planner::default(),
            calendar_open: false,
            calendar_year: fallback_today.year(),
            calendar_month: fallback_today.month() as u8,
            calendar_today: fallback_today,
            save_error: None,
            pending: Vec::new(),
            close_when_saved: None,
            inbox: Arc::default(),
            jobs: None,
            generation: 0,
            inline: false,
            in_flight: 0,
            #[cfg(test)]
            hold: Arc::default(),
        }
    }
}

impl Study {
    pub fn new(inline: bool) -> Self {
        Self {
            inline,
            ..Self::default()
        }
    }

    #[allow(dead_code, reason = "called by the Study Hub calendar toggle")]
    pub fn toggle_calendar(&mut self) {
        self.calendar_open = !self.calendar_open;
    }

    #[allow(dead_code, reason = "called by the Study Hub calendar navigation")]
    pub fn shift_calendar_month(&mut self, delta: i32) {
        let (year, month) =
            core_review::shift_month(self.calendar_year, self.calendar_month, delta);
        self.calendar_year = year;
        self.calendar_month = month;
    }

    #[allow(dead_code, reason = "consumed by the Study Hub exam calendar view")]
    pub fn calendar_month_model(&self) -> Option<core_review::CalendarMonth> {
        let overview = self.planner.overview.as_ref()?.as_ref().ok()?;
        let exams: Vec<Exam> = overview.exams.iter().map(|row| row.exam.clone()).collect();
        Some(core_review::build_exam_calendar(
            self.calendar_year,
            self.calendar_month,
            self.calendar_today,
            &exams,
            &overview.forecast,
        ))
    }

    pub fn set_waker(&self, waker: Waker) {
        self.inbox.lock().unwrap().waker = Some(waker);
    }

    pub fn is_open(&self) -> bool {
        self.overlay.is_some()
    }

    /// How many ratings are not in the log, and whether the worker is still writing any.
    pub fn unsaved(&self) -> (usize, bool) {
        (
            self.pending.len(),
            self.pending.iter().any(|pending| pending.failed.is_none()),
        )
    }

    fn can_skip_card(&self) -> bool {
        self.in_flight == 0
            && self.pending.is_empty()
            && matches!(&self.overlay, Some(Overlay::Card(session)) if session.index + 1 < session.cards.len())
    }

    /// The unsaved rating of the session on screen.
    fn current_pending(&self) -> Option<&Pending> {
        self.pending
            .iter()
            .find(|pending| pending.generation == self.generation)
    }

    fn submit(&mut self, job: Job) {
        if matches!(job, Job::Append { .. }) {
            self.in_flight += 1;
        }
        let inbox = Arc::clone(&self.inbox);
        if self.inline {
            deliver(&inbox, run(job));
            return;
        }
        if self.jobs.is_none() {
            let (jobs, incoming) = mpsc::channel::<Job>();
            let worker = Arc::clone(&inbox);
            #[cfg(test)]
            let hold = Arc::clone(&self.hold);
            let served = rune::task::serve("margen-study", incoming, move |job| {
                #[cfg(test)]
                let _held = hold.lock().unwrap();
                deliver(&worker, run(job));
                std::ops::ControlFlow::Continue(())
            });
            if served.is_err() {
                self.save_error = Some(i18n::t(Msg::StudyWorkerFailed).to_owned());
                return;
            }
            self.jobs = Some(jobs);
        }
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }

    fn take(&self) -> Vec<Message> {
        std::mem::take(&mut self.inbox.lock().unwrap().messages)
    }
}

fn deliver(inbox: &Arc<Mutex<Inbox>>, message: Message) {
    let waker = {
        let mut inbox = inbox.lock().unwrap();
        inbox.messages.push(message);
        inbox.waker.clone()
    };
    if let Some(waker) = waker {
        waker();
    }
}

impl State {
    /// Opens a review session: today's cards, with each rating written to the log.
    pub fn start_study(&mut self, scope: Scope) {
        self.start_session(scope, Mode::Review);
    }

    /// Opens the overlay and queues the load. A second request replaces the first.
    pub fn start_session(&mut self, scope: Scope, mode: Mode) {
        self.study.generation += 1;
        self.study.save_error = None;
        self.retry_unsaved();
        self.study.overlay = Some(Overlay::Loading(scope.clone()));
        let job = Job::Load {
            root: self.root.clone(),
            scope,
            mode,
            study: self.settings.config.study.clone(),
            generation: self.study.generation,
            purpose: Purpose::Session,
        };
        self.study.submit(job);
    }

    /// Opens the planner and asks the worker for the exams and the progress.
    pub fn open_planner(&mut self) {
        let already_planner = matches!(self.study.overlay, Some(Overlay::Planner));
        let today = now().date();
        self.study.calendar_today = today;
        if !already_planner {
            self.study.calendar_year = today.year();
            self.study.calendar_month = today.month() as u8;
        }
        self.study.generation += 1;
        self.study.planner.error = None;
        self.study.planner.overview = None;
        self.study.overlay = Some(Overlay::Planner);
        let job = Job::Overview {
            root: self.root.clone(),
            study: self.settings.config.study.clone(),
            generation: self.study.generation,
        };
        self.study.submit(job);
    }

    pub fn begin_edit_exam(&mut self, id: &str) {
        let planner = &mut self.study.planner;
        if planner.saving {
            return;
        }
        let Some(exam) = planner
            .overview
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|overview| overview.exams.iter().find(|row| row.exam.id == id))
            .map(|row| &row.exam)
        else {
            return;
        };
        planner.name = TextEdit::new(exam.name.clone());
        planner.date = TextEdit::new(format_date(exam.date));
        planner.subject = TextEdit::new(exam.subject.to_string());
        planner.priority = TextEdit::new(exam.priority_notes.join(", "));
        planner.editing_id = Some(exam.id.clone());
        planner.error = None;
    }

    pub fn cancel_edit_exam(&mut self) {
        let planner = &mut self.study.planner;
        if planner.saving {
            return;
        }
        planner.name = TextEdit::default();
        planner.date = TextEdit::default();
        planner.subject = TextEdit::default();
        planner.priority = TextEdit::default();
        planner.editing_id = None;
        planner.error = None;
    }

    /// Records the exam in the planner's form. The form stays filled when it is not valid.
    pub fn add_exam(&mut self) {
        let planner = &mut self.study.planner;
        if planner.saving {
            return;
        }
        let name = planner.name.text.trim().to_owned();
        let subject = Subject::parse(&planner.subject.text);
        let date = parse_date(&planner.date.text);
        planner.error = if name.is_empty() {
            Some(i18n::t(Msg::StudyExamNeedsName).to_owned())
        } else if date.is_none() {
            Some(i18n::t(Msg::StudyExamNeedsDate).to_owned())
        } else if subject.is_empty() {
            Some(i18n::t(Msg::StudyExamNeedsScope).to_owned())
        } else {
            None
        };
        let Some(date) = date.filter(|_| planner.error.is_none()) else {
            return;
        };
        let exam = Exam {
            id: planner
                .editing_id
                .clone()
                .unwrap_or_else(|| store::exam_id(&name, now())),
            name,
            date,
            subject,
            priority_notes: Vec::new(),
        }
        .with_priority_notes(planner.priority.text.split(','));
        self.save_exam_line(exam.to_jsonl());
    }

    /// Removes an exam by appending its removal. Its earlier lines stay in the file.
    pub fn remove_exam(&mut self, id: &str) {
        if !self.study.planner.saving {
            self.save_exam_line(Exam::removal(id));
        }
    }

    fn save_exam_line(&mut self, line: String) {
        self.study.planner.saving = true;
        let job = Job::SaveExam {
            root: self.root.clone(),
            line,
        };
        self.study.submit(job);
    }

    /// Starts a session over the planner's subject filter.
    pub fn study_filter(&mut self, mode: Mode) {
        let subject = Subject::parse(&self.study.planner.filter.text);
        if subject.is_empty() {
            self.study.planner.error = Some(i18n::t(Msg::StudyFilterEmpty).to_owned());
            return;
        }
        self.start_session(Scope::Subject(subject), mode);
    }

    /// When the poll should run next for a mock exam's countdown.
    pub fn study_wake(&self, clock: f64) -> Option<f64> {
        match &self.study.overlay {
            Some(Overlay::Card(session)) => {
                let deadline = session.deadline?;
                Some((clock.floor() + 1.0).min(deadline))
            }
            _ => None,
        }
    }

    /// Reports the due and new counts for the vault as a notice.
    pub fn count_due_cards(&mut self) {
        let job = Job::Load {
            root: self.root.clone(),
            scope: Scope::Vault,
            mode: Mode::Review,
            study: self.settings.config.study.clone(),
            generation: self.study.generation,
            purpose: Purpose::Count,
        };
        self.study.submit(job);
    }

    /// Whether the window may close (`Held::Close`) or the app may quit (`Held::Quit`) now. A
    /// rating that is not in the log blocks it: the failed ones are written again on the worker,
    /// the bar says what is waiting, and the close or quit completes by itself once the log holds
    /// them all. "Discard" in the bar gives them up.
    pub fn may_close(&mut self, held: Held) -> bool {
        self.drain_study(0.0);
        if self.study.pending.is_empty() {
            return true;
        }
        // A quit outranks a close: both end the session, and only a quit ends the app.
        if self.study.close_when_saved != Some(Held::Quit) {
            self.study.close_when_saved = Some(held);
        }
        self.retry_unsaved();
        false
    }

    /// The close or quit that was held back, once every rating is in the log.
    pub fn study_close_ready(&mut self) -> Option<Held> {
        if self.study.pending.is_empty() {
            self.study.close_when_saved.take()
        } else {
            None
        }
    }

    /// Writes every unsaved rating on this thread. Only for the window's last moments, when the
    /// app is ending anyway and the worker may never report back: `on_quit` runs after a quit
    /// nothing could hold back (a programmatic quit, a Windows logoff, or a platform without a
    /// quit request), and `on_close` after a close that skipped the request. Writing a record the
    /// worker already wrote is harmless, because an append skips a line the log holds.
    pub fn flush_study_blocking(&mut self) {
        self.drain_study(0.0);
        let root = self.root.clone();
        self.study.pending.retain_mut(|pending| {
            match store::append_review(&root, pending.record.clone()) {
                Ok(()) => false,
                Err(error) => {
                    pending.failed = Some(error);
                    true
                }
            }
        });
    }

    /// Asks the worker to write every failed rating again.
    pub fn retry_unsaved(&mut self) {
        let mut jobs = Vec::new();
        for pending in &mut self.study.pending {
            if pending.failed.take().is_some() {
                jobs.push(Job::Append {
                    root: self.root.clone(),
                    record: pending.record.clone(),
                });
            }
        }
        if !jobs.is_empty() {
            self.study.save_error = None;
        }
        for job in jobs {
            self.study.submit(job);
        }
    }

    /// Gives up the ratings that are not in the log. Only the user does this.
    pub fn discard_unsaved(&mut self) {
        self.study.pending.clear();
        self.study.save_error = None;
        self.study.close_when_saved = None;
    }

    pub fn close_study(&mut self) {
        self.study.generation += 1;
        self.study.overlay = None;
    }

    /// Shows the answer of the current card.
    pub fn reveal_card(&mut self) {
        if let Some(Overlay::Card(session)) = &mut self.study.overlay {
            session.revealed = true;
        }
    }

    pub fn skip_card(&mut self, clock: f64) {
        if !self.study.can_skip_card() {
            return;
        }
        // Invalidate any refresh of the previous card, even when both cards share a note.
        self.study.generation += 1;
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        session.cards[session.index..].rotate_left(1);
        session.revealed = false;
        session.confirmed = false;
        session.shown_at = clock;
        self.after_card_change();
    }

    fn skip_card_from_input(&mut self, tx: &mut Tx) {
        if self.study.can_skip_card() {
            self.skip_card(tx.clock());
            tx.focus_when_shown("study:reveal", tx.focus_visible());
        }
    }

    /// Rates the current card: the record goes to the worker and the card shows as saving. The
    /// session advances when the worker confirms (see `drain_study`). A rating before the answer
    /// is shown, before the card is confirmed, or while one of this session is unsaved is ignored.
    pub fn rate_card(&mut self, rating: Rating, clock: f64) {
        if self.study.current_pending().is_some() {
            return;
        }
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        if !session.revealed || !session.confirmed {
            return;
        }
        let Some(card) = session.current() else {
            return;
        };
        // A quick review and a mock exam never reach the log, so they advance at once.
        if session.mode != Mode::Review {
            self.advance_card(rating, clock);
            return;
        }
        let elapsed_ms = ((clock - session.shown_at).max(0.0) * 1000.0) as u64;
        match store::record(&card.key, rating, now(), elapsed_ms) {
            Ok(record) => {
                self.study.save_error = None;
                self.study.pending.push(Pending {
                    record: record.clone(),
                    rating,
                    generation: self.study.generation,
                    failed: None,
                });
                let job = Job::Append {
                    root: self.root.clone(),
                    record,
                };
                self.study.submit(job);
            }
            Err(error) => self.study.save_error = Some(error),
        }
    }

    /// Writes the failed ratings again, on the worker.
    pub fn retry_save(&mut self) {
        self.retry_unsaved();
    }

    /// A rating the worker has written: count it and show the next card.
    fn rating_saved(&mut self, saved: Pending, clock: f64) {
        if saved.generation != self.study.generation {
            return;
        }
        self.advance_card(saved.rating, clock);
    }

    /// Counts a rating of the current card and shows the next one.
    fn advance_card(&mut self, rating: Rating, clock: f64) {
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        if let Some(slot) = RATINGS.iter().position(|known| *known == rating) {
            session.rated[slot] += 1;
        }
        session.last_failed = if rating == Rating::Again {
            session.cards.get(session.index).cloned()
        } else {
            None
        };
        if session.mode == Mode::Mock
            && let Some(card) = session.cards.get(session.index)
        {
            let (right, asked) = session.results.entry(card.note.clone()).or_default();
            *right += usize::from(rating != Rating::Again);
            *asked += 1;
        }
        session.index += 1;
        session.revealed = false;
        session.confirmed = false;
        session.shown_at = clock;
        self.after_card_change();
    }

    /// Ends the session when no card is left, and otherwise re-reads the next card's note so an
    /// edit made while the session ran shows up.
    fn after_card_change(&mut self) {
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        let Some(next) = session.current() else {
            let summary = session.summary();
            self.study.overlay = Some(Overlay::Summary(summary));
            return;
        };
        let job = Job::Refresh {
            root: self.root.clone(),
            note: next.note.clone(),
            generation: self.study.generation,
        };
        self.study.submit(job);
    }

    /// Applies finished jobs. Returns whether anything visible changed.
    pub fn drain_study(&mut self, clock: f64) -> bool {
        let mut changed = false;
        // A message can queue a job whose answer is already in the inbox when jobs run inline,
        // so the inbox is drained until it stays empty.
        loop {
            let messages = self.study.take();
            if messages.is_empty() {
                break;
            }
            changed = true;
            self.apply_study_messages(messages, clock);
        }
        changed | self.tick_mock(clock)
    }

    fn apply_study_messages(&mut self, messages: Vec<Message>, clock: f64) {
        for message in messages {
            match message {
                Message::Saved { review, result } => {
                    self.study.in_flight = self.study.in_flight.saturating_sub(1);
                    let at = self
                        .study
                        .pending
                        .iter()
                        .position(|pending| review_id(&pending.record) == review);
                    match (result, at) {
                        (Ok(()), Some(at)) => {
                            let saved = self.study.pending.remove(at);
                            self.rating_saved(saved, clock);
                        }
                        (Err(error), Some(at)) => {
                            self.study.pending[at].failed = Some(error.clone());
                            self.study.save_error = Some(error);
                        }
                        // Discarded while the worker was writing.
                        (_, None) => {}
                    }
                }
                Message::Loaded {
                    generation,
                    purpose: Purpose::Count,
                    result,
                    ..
                } => {
                    let _ = generation;
                    self.show_notice(match result {
                        Ok(loaded) => count_notice(&loaded),
                        Err(error) => i18n::fill(Msg::StudyCouldNotCount, &error),
                    });
                }
                Message::Loaded {
                    generation,
                    scope,
                    mode,
                    result,
                    ..
                } if generation == self.study.generation => {
                    self.study.overlay = Some(match result {
                        Err(error) => Overlay::Error(error),
                        Ok(loaded) if loaded.cards.is_empty() => Overlay::Empty {
                            scope,
                            later: loaded.later,
                            skipped: loaded.skipped.len(),
                        },
                        Ok(loaded) => {
                            let deadline = (mode == Mode::Mock).then_some(
                                clock + loaded.cards.len() as f64 * store::MOCK_SECONDS_PER_CARD,
                            );
                            let session = Session {
                                scope,
                                mode,
                                deadline,
                                remaining: None,
                                results: BTreeMap::new(),
                                cards: loaded.cards,
                                index: 0,
                                revealed: false,
                                confirmed: false,
                                shown_at: clock,
                                rated: [0; 4],
                                dropped: 0,
                                skipped: loaded.skipped.len(),
                                last_failed: None,
                            };
                            Overlay::Card(Box::new(session))
                        }
                    });
                    self.after_card_change();
                }
                Message::Loaded { .. } => {}
                Message::Overview { generation, result } => {
                    if generation == self.study.generation {
                        self.study.planner.overview = Some(*result);
                    }
                }
                Message::ExamSaved { result } => {
                    self.study.planner.saving = false;
                    match result {
                        Ok(()) => {
                            self.cancel_edit_exam();
                            if matches!(self.study.overlay, Some(Overlay::Planner)) {
                                self.open_planner();
                            }
                        }
                        Err(error) => self.study.planner.error = Some(error),
                    }
                }
                Message::Refreshed {
                    generation,
                    note,
                    result,
                } if generation == self.study.generation => {
                    self.apply_refresh(&note, result);
                }
                Message::Refreshed { .. } => {}
            }
        }
    }

    /// Updates a mock exam's countdown and ends the exam when its time is up. Returns whether
    /// the countdown or the overlay changed.
    fn tick_mock(&mut self, clock: f64) -> bool {
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return false;
        };
        let Some(deadline) = session.deadline else {
            return false;
        };
        let remaining = (deadline - clock).max(0.0).ceil() as u64;
        if session.remaining == Some(remaining) {
            return false;
        }
        session.remaining = Some(remaining);
        if remaining == 0 {
            let summary = session.summary();
            self.study.overlay = Some(Overlay::Summary(summary));
        }
        true
    }

    /// Updates the unreviewed cards of `note` to what the note holds now: edited text replaces
    /// the snapshot, and a card whose id is gone, or a note that cannot be read, drops out. The
    /// ratings already given stay in the log either way.
    fn apply_refresh(&mut self, note: &str, result: Result<Vec<CardView>, String>) {
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        let fresh = result.unwrap_or_default();
        let mut kept = Vec::new();
        for (position, card) in std::mem::take(&mut session.cards).into_iter().enumerate() {
            if position < session.index || card.note != note {
                kept.push(card);
            } else if let Some(update) = fresh.iter().find(|candidate| candidate.key == card.key) {
                kept.push(CardView {
                    maturity: card.maturity,
                    intervals: card.intervals,
                    ..update.clone()
                });
            } else {
                session.dropped += 1;
            }
        }
        session.cards = kept;
        if session.index >= session.cards.len() {
            let summary = session.summary();
            self.study.overlay = Some(Overlay::Summary(summary));
            return;
        }
        // The card now current is confirmed only when this note is its own; otherwise a card from
        // another note moved up and its note is read next.
        session.confirmed = session.current().is_some_and(|card| card.note == note);
        if !session.confirmed {
            self.after_card_change();
        }
    }

    /// Closes the session and opens the current card's note in the active pane, at the card. A
    /// rating not yet in the log stays pending, as after Escape.
    pub fn open_card_note(&mut self, tx: &mut Tx) {
        let Some(Overlay::Card(session)) = &self.study.overlay else {
            return;
        };
        let Some(card) = session.current() else {
            return;
        };
        let (note, line) = (card.note.clone(), card.line);
        self.close_study();
        let target = LineTarget {
            line: line + 1,
            needle: String::new(),
        };
        self.open_search_match(&note, Some(target), tx);
    }
}

impl State {
    /// The card "Explain with AI" explains: the current one once its answer shows, otherwise the
    /// one just rated Again. A mock exam offers no help while it runs.
    pub(crate) fn study_card_to_explain(&self) -> Option<&CardView> {
        if !self.settings.config.ai.enabled {
            return None;
        }
        let Some(Overlay::Card(session)) = &self.study.overlay else {
            return None;
        };
        if session.mode == Mode::Mock {
            return None;
        }
        if session.revealed {
            session.current()
        } else {
            session.last_failed.as_ref()
        }
    }

    /// Closes the session, keeping any unsaved rating pending as Escape does, and asks the AI
    /// panel to explain the card from its source note.
    pub(crate) fn explain_study_card_with_ai(&mut self, tx: &mut Tx) {
        let Some(card) = self.study_card_to_explain() else {
            return;
        };
        let (note, front, back) = (card.note.clone(), card.front.clone(), card.back.clone());
        let Ok(path) = core_vault::VaultPath::new(&note) else {
            return;
        };
        self.close_study();
        self.ai_explain_study_card(&path, &front, &back, tx);
    }

    /// Runs an AI study workflow from the hub: the overlay closes so the panel's answer shows.
    pub(crate) fn study_ai_action(&mut self, tx: &mut Tx, run: impl FnOnce(&mut State, &mut Tx)) {
        if !self.settings.config.ai.enabled {
            return;
        }
        self.close_study();
        run(self, tx);
    }
}

fn count_notice(loaded: &Loaded) -> String {
    if loaded.due + loaded.new + loaded.later == 0 {
        return i18n::t(Msg::StudyNoCardsInVault).to_owned();
    }
    [
        strings::due_count(loaded.due),
        strings::new_count(loaded.new),
        strings::later_count(loaded.later),
    ]
    .join(", ")
}

/// Keys while the overlay is open: Space or Enter shows the answer, `1` to `4` rate, `o` opens the
/// note, `s` defers a card, and Escape closes. Tab stays available for keyboard navigation.
pub fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !state.study.is_open() {
        return false;
    }
    let plain = !(event.mods.cmd || event.mods.ctrl || event.mods.alt || event.mods.logo);
    // The planner holds text fields and buttons: Tab moves between them and a focused field
    // takes its keys before this runs. Escape closes it, and other keys stay with the overlay.
    if matches!(state.study.overlay, Some(Overlay::Planner)) {
        match event.key {
            Key::Escape => state.close_study(),
            Key::Tab => return false,
            _ => {}
        }
        return true;
    }
    match &event.key {
        Key::Escape => state.close_study(),
        Key::Tab => return false,
        Key::Enter if plain => state.reveal_card(),
        Key::Text(text) if plain => match text.as_str() {
            " " => state.reveal_card(),
            "o" => state.open_card_note(tx),
            "s" => state.skip_card_from_input(tx),
            "r" => state.retry_unsaved(),
            "e" => state.explain_study_card_with_ai(tx),
            digit => {
                let rating = digit.parse::<u8>().ok().and_then(Rating::from_level);
                if let Some(rating) = rating {
                    state.rate_card(rating, tx.clock());
                }
            }
        },
        _ => {}
    }
    true
}

/// The study commands the palette lists.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            "study:note",
            "Study: Review flashcards in this note",
            |state, _| match state.active_path().map(str::to_owned) {
                Some(path) => state.start_study(Scope::Note(path)),
                None => state.show_notice(i18n::t(Msg::StudyOpenNoteFirst).to_owned()),
            },
        ),
        Command::new(
            "study:quick",
            "Study: Quick review of this note",
            |state, _| match state.active_path().map(str::to_owned) {
                Some(path) => state.start_session(Scope::Note(path), Mode::Quick),
                None => state.show_notice(i18n::t(Msg::StudyOpenNoteFirst).to_owned()),
            },
        ),
        Command::new(
            "study:vault",
            "Study: Review flashcards in the vault",
            |state, _| {
                state.start_study(Scope::Vault);
            },
        ),
        Command::new(
            "study:planner",
            "Study: Open exams and progress",
            |state, _| state.open_planner(),
        ),
        Command::new("study:due", "Study: Show due card count", |state, _| {
            state.count_due_cards();
        }),
        Command::new("study:retry", "Study: Retry unsaved ratings", |state, _| {
            state.retry_unsaved()
        }),
        Command::new(
            "study:discard",
            "Study: Discard unsaved ratings",
            |state, _| state.discard_unsaved(),
        ),
        Command::new(EXPLAIN_CARD, "Explain card with AI", |state, tx| {
            state.explain_study_card_with_ai(tx)
        })
        .when(|state| state.study_card_to_explain().is_some()),
    ]
}

#[cfg(test)]
mod tests;
