//! FSRS-5 scheduling, the append-only review log and exam plans for Margen.
//!
//! The crate is pure logic: it never reads the system clock and never touches the filesystem.
//! Callers pass the timestamp of each review and the bytes of `.app/study/reviews.jsonl`; this
//! crate decides when a card is next due, merges two devices' logs, rebuilds every card from
//! them and plans the run-up to an exam. Builds for native and `wasm32-unknown-unknown` alike.
//!
//! ```
//! use core_review::{
//!     DailyQueue, ExamPlan, PlanConfig, QueueConfig, Rating, Record, ReviewLog, Scheduler,
//! };
//! use std::collections::BTreeMap;
//! use time::macros::{date, datetime};
//!
//! let scheduler = Scheduler::new();
//! let mut log = ReviewLog::new();
//! log.push(
//!     Record::new(
//!         "Pitches.md#^c-3f9a",
//!         datetime!(2025-01-01 09:00 UTC),
//!         Rating::Good,
//!         "laptop",
//!         "9f2c4b1e8a7d6350c1b2a3d4e5f60718",
//!     )
//!     .unwrap(),
//! )
//! .unwrap();
//!
//! let states = log.rebuild(&scheduler);
//! let card = "Pitches.md#^c-3f9a".to_string();
//! let queue = DailyQueue::build(
//!     &[card],
//!     &states,
//!     datetime!(2025-01-05 00:00 UTC),
//!     &QueueConfig::default(),
//! );
//! assert_eq!(queue.due, ["Pitches.md#^c-3f9a"]);
//! assert!(queue.new.is_empty());
//!
//! let exam = ExamPlan::new(
//!     &[],
//!     &BTreeMap::new(),
//!     date!(2025-01-01),
//!     date!(2025-01-08),
//!     PlanConfig::default(),
//! );
//! assert!(exam.warning().is_none());
//! ```
//!
//! # Scheduler
//!
//! [`Scheduler`] implements FSRS-5 with the published default weights and a desired retention of
//! 90%. It is deterministic: the same state, rating and timestamp always produce the same next
//! state, because memory decays by whole elapsed days and intervals are rounded to whole days.
//! There is no optimizer and no fuzzing in the MVP.
//!
//! Three simplifications, so the log and the daily queue stay readable:
//!
//! - No intraday learning steps. Anki reviews a new card after one minute and again after ten;
//!   that needs sub-day scheduling and a queue that polls. Here the first rating schedules the
//!   card with FSRS's initial stability, so a card rated Again is due tomorrow and one rated Easy
//!   in about two weeks. Same-day reviews still apply FSRS's short-term stability update, which
//!   is what a review seconds after another one means.
//! - Every state is review state. There is no separated learning or relearning phase: an Again
//!   on a mature card updates stability and difficulty through the lapse branch and the next
//!   interval restarts from that lower stability.
//! - Every stability stays within FSRS's bounds, 0.01 to 36500 days, so a long run of Again
//!   reviews cannot drive it to zero, and intervals are capped at 100 years, as in Anki.
//!
//! # Review log
//!
//! [`Record`] is one line of `.app/study/reviews.jsonl`:
//!
//! ```json
//! {"card_id":"Pitches.md#^c-3f9a","ts":"2025-01-01T09:00:00Z","rating":3,"device":"laptop","elapsed_ms":4200,"id":"9f2c4b1e8a7d6350c1b2a3d4e5f60718"}
//! ```
//!
//! `id` is a random 128-bit value the app generates once per review, so a retry and the same
//! review on another device are one event. Records written before ids existed omit it and are
//! identified by their whole content instead. Timestamps are UTC from 1970 through 9999: `Record`
//! rejects anything else, and the parser keeps such a line as an unparsed line instead.
//!
//! [`ReviewLog`] holds every line of the file, parsed or not, with its original bytes, and merges
//! logs from two devices without dropping or rewriting a line. Unknown fields and malformed lines
//! therefore survive a sync. [`ReviewLog::rebuild`] replays the log into [`CardState`]s, so the
//! schedule is derived data and the log is the source of truth.
//!
//! Reading and appending the file go through the vault's storage, not this crate: the app reads
//! the bytes, calls [`ReviewLog::parse`], appends one [`Record::to_jsonl`] line per review and
//! writes the merged log back after a sync. The merge keeps every record, so rewriting the file
//! in canonical order never loses or edits history.
//!
//! # Exams
//!
//! [`Exam`] is one line of `.app/study/exams.jsonl`: an id, a name, a date and the [`Subject`]
//! it covers (folders, tags and notes). The file is only appended to: editing an exam appends
//! its new line and removing one appends a removal, so two devices' files merge like the review
//! log. [`ExamPlan`] turns an exam's cards and their states into the daily new-card target. An
//! exam may name priority notes: [`DailyQueue`] shows their cards before the rest when the app
//! passes them as [`QueueConfig::priority`].
//!
//! # Progress and forecast
//!
//! [`Progress`] summarizes a vault's states, streak and recent retention. [`ActivityDay`] counts
//! reviews per UTC day for the heatmap, [`SubjectRetention`] gives the observed pass rate of each
//! subject the caller attributes cards to, and [`ForecastDay`] projects the cards due on each of
//! the coming days. All three take the instant or date they work from as an argument, so they are
//! exact in tests, and all three count a review written twice once.
//!
//! [`build_exam_calendar`] lays a month out as an ISO week grid, marks today, and puts each day's
//! forecast workload and the exams dated on it in place, so the study screen can show countdowns
//! without doing date arithmetic of its own. [`shift_month`] moves the grid one month at a time.
//!
//! # Clock
//!
//! Nothing in this crate calls `OffsetDateTime::now_utc()` or `now_local()`. The caller captures
//! the timestamp of a review once, writes it to the log and passes it here, so tests and replay
//! are exact.

mod calendar;
mod exam;
mod forecast;
mod log;
mod plan;
mod progress;
mod queue;
mod rating;
mod record;
mod scheduler;

pub use calendar::{CalendarDay, CalendarExam, CalendarMonth, build_exam_calendar, shift_month};
pub use exam::{EXAMS_PATH, Exam, Subject, format_date, parse_date};
pub use forecast::{FORECAST_DAYS, ForecastDay};
pub use log::{Conflict, LineProblem, ReviewLog};
pub use plan::{EXAM_RETENTION, EXAM_WINDOW_DAYS, ExamPlan, PlanConfig, PlanStatus};
pub use progress::{
    ActivityDay, MATURE_DAYS, Progress, RETENTION_DAYS, RetentionWindow, SubjectRetention,
};
pub use queue::{DEFAULT_NEW_PER_DAY, DailyQueue, QueueConfig};
pub use rating::Rating;
pub use record::{MAX_REVIEW_YEAR, MIN_REVIEW_YEAR, Record, TimestampError};
pub use scheduler::{
    CardState, DEFAULT_RETENTION, MAX_INTERVAL_DAYS, MAX_STABILITY_DAYS, MIN_STABILITY_DAYS,
    Scheduler,
};

/// Stable identifier of a flashcard, such as `Pitches.md#^c-3f9a`.
///
/// The id names the source note and the block reference the card lives on, so editing a card's
/// text keeps its history. This crate never interprets the id.
pub type CardId = String;

/// Review log path, relative to the vault root. The file syncs with the notes.
pub const REVIEWS_PATH: &str = ".app/study/reviews.jsonl";
