use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use time::OffsetDateTime;

use crate::CardId;
use crate::record::{Record, TimestampError};
use crate::scheduler::{CardState, Scheduler};

/// A line of `.app/study/reviews.jsonl` that is not a record. The log keeps the line; it is just
/// not a review the scheduler can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineProblem {
    /// One-based line number, so an editor can jump to it.
    pub line: usize,
    /// Why the line did not parse.
    pub message: String,
}

impl fmt::Display for LineProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// Records that share an id but differ in a known field.
///
/// Two devices have separate clocks and separate randomness, so this is a genuine ambiguity. The
/// log keeps every line; the app decides whether to keep both ratings or show the collision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The id both records claim.
    pub id: String,
    /// The card the first record names.
    pub card_id: String,
    /// The instant the first record names.
    pub ts: OffsetDateTime,
    /// The device the first record names.
    pub device: String,
    /// The distinct records, in log order, at least two.
    pub records: Vec<Record>,
}

/// A parsed line: the record plus the bytes it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Line {
    record: Record,
    raw: String,
}

impl Line {
    fn new(record: Record, raw: String) -> Self {
        Self { record, raw }
    }
}

impl Ord for Line {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.record
            .cmp(&other.record)
            .then_with(|| self.raw.cmp(&other.raw))
    }
}

impl PartialOrd for Line {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The review history of a vault: every line of the log, parsed or not.
///
/// The log is append-only on disk: a review adds one line and existing lines are never rewritten.
/// A log holds the original bytes of every line it read, including fields this version does not
/// know and lines that do not parse, so writing it back loses no line. Persistence deduplicates by
/// those bytes alone: two lines that mean the same review but differ in a field this version does
/// not model are two lines and both survive.
///
/// In memory the log is sorted by the timestamp each review recorded, which makes
/// [`merge`](Self::merge) commutative and idempotent: merging two devices' logs gives the same
/// bytes whichever device merges first, and merging a log into itself changes nothing. Sorting
/// means writing a log back can move a line; the bytes of every line stay as they were. Replay
/// collapses the lines of one review, so a retried record never counts twice.
///
/// ```
/// use core_review::{Rating, Record, ReviewLog};
/// use time::macros::datetime;
///
/// let good = Record::new(
///     "Note.md#^c-1",
///     datetime!(2025-01-01 09:00 UTC),
///     Rating::Good,
///     "laptop",
///     "0a1b2c3d4e5f60718293a4b5c6d7e8f9",
/// )
/// .expect("a review this year");
/// let again = Record::new(
///     "Note.md#^c-1",
///     datetime!(2025-01-02 18:30 UTC),
///     Rating::Again,
///     "phone",
///     "1f2e3d4c5b6a79880716253443526170",
/// )
/// .expect("a review this year");
///
/// let mut laptop = ReviewLog::new();
/// laptop.push(good).expect("a review this year");
/// let mut phone = ReviewLog::new();
/// phone.push(again).expect("a review this year");
///
/// laptop.merge(&phone);
/// assert_eq!(laptop.len(), 2);
/// assert_eq!(laptop.records().next().unwrap().device, "laptop");
/// assert_eq!(laptop.records().nth(1).unwrap().device, "phone");
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewLog {
    /// Parsed lines, sorted by record and then by their bytes.
    lines: Vec<Line>,
    /// Lines that did not parse, sorted and deduplicated byte for byte.
    unparsed: Vec<String>,
}

impl ReviewLog {
    /// An empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of parsed lines. A review whose line changed between versions counts once per line.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether the log holds no parsed review lines. It may still hold lines that did not parse.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The records in canonical order: by the timestamp each review recorded, then by card,
    /// device, rating, duration and id.
    ///
    /// A record whose line only differs from another's in an unknown field appears twice here;
    /// [`rebuild`](Self::rebuild) replays it once.
    pub fn records(&self) -> impl Iterator<Item = &Record> {
        self.lines.iter().map(|line| &line.record)
    }

    /// The lines that did not parse, in byte order. They are written back untouched.
    pub fn unparsed(&self) -> impl Iterator<Item = &str> {
        self.unparsed.iter().map(String::as_str)
    }

    /// Read a log file. Blank lines are skipped, a malformed line is kept and reported.
    ///
    /// Every other line keeps its exact bytes, so writing the log back preserves unknown fields
    /// and lines this version does not understand. A byte-order mark at the start of a line is
    /// ignored when parsing and kept when writing. Line endings are normalized to `\n`.
    pub fn parse(text: &str) -> (Self, Vec<LineProblem>) {
        let mut log = Self::new();
        let mut problems = Vec::new();

        for (index, line) in text.split('\n').enumerate() {
            let content = line.trim_start_matches('\u{feff}').trim();
            if content.is_empty() {
                continue;
            }
            match serde_json::from_str::<Record>(content) {
                Ok(record) => {
                    log.insert(Line::new(record, line.to_string()));
                }
                Err(error) => {
                    log.insert_unparsed(line.to_string());
                    problems.push(LineProblem {
                        line: index + 1,
                        message: error.to_string(),
                    });
                }
            }
        }

        (log, problems)
    }

    /// Add a record, writing it in canonical form. Returns `false` when that exact line is already
    /// in the log, which is a retry of the same review.
    ///
    /// # Errors
    ///
    /// When the record's timestamp is outside the accepted range.
    pub fn push(&mut self, record: Record) -> Result<bool, TimestampError> {
        let mut raw = record.to_jsonl()?;
        raw.pop();
        Ok(self.insert(Line::new(record, raw)))
    }

    /// Add every line of `other`, dropping only lines that are byte for byte the same.
    ///
    /// Merging is a union followed by the canonical sort, so `a.merge(b)` and `b.merge(a)` produce
    /// the same log and merging the same log twice adds nothing. A review retried with the same
    /// bytes stays one line; the same review with different bytes stays two, so a field this
    /// version does not model is never thrown away.
    pub fn merge(&mut self, other: &Self) {
        self.lines.extend_from_slice(&other.lines);
        self.lines.sort();
        self.lines.dedup();

        self.unparsed.extend_from_slice(&other.unparsed);
        self.unparsed.sort();
        self.unparsed.dedup();
    }

    /// Groups of records that share an id but differ in a known field.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut by_id: BTreeMap<&str, BTreeSet<&Record>> = BTreeMap::new();
        for record in self.records() {
            if let Some(id) = record.review_id() {
                by_id.entry(id).or_default().insert(record);
            }
        }

        by_id
            .into_iter()
            .filter(|(_, records)| records.len() > 1)
            .map(|(id, records)| {
                let ordered: Vec<&Record> = records.into_iter().collect();
                Conflict {
                    id: id.to_string(),
                    card_id: ordered[0].card_id.clone(),
                    ts: ordered[0].ts,
                    device: ordered[0].device.clone(),
                    records: ordered.into_iter().cloned().collect(),
                }
            })
            .collect()
    }

    /// Replay the log into one state per reviewed card.
    ///
    /// Records are replayed in the order they were recorded, and the lines of one review, same id
    /// and same known fields, count once. A review replayed from a device whose clock ran ahead of
    /// another's lands where its timestamp says, not where the sync order says: two records for
    /// one card whose clocks disagree replay in the wrong order and the recovered state is
    /// approximate. Cards with no records are absent: they are new. A [`Conflict`] contributes
    /// both of its records, in that same order.
    pub fn rebuild(&self, scheduler: &Scheduler) -> BTreeMap<CardId, CardState> {
        let mut states: BTreeMap<CardId, CardState> = BTreeMap::new();
        let mut replayed: Option<&Record> = None;
        for record in self.records() {
            if replayed == Some(record) {
                continue;
            }
            replayed = Some(record);
            let previous = states.get(&record.card_id).copied();
            let state = scheduler.review(previous.as_ref(), record.rating, record.ts);
            states.insert(record.card_id.clone(), state);
        }
        states
    }

    /// The whole log as it is written to disk: every line, record or not, in canonical order.
    ///
    /// Parsed records come first, by the timestamp each review recorded, then the lines that did
    /// not parse, in byte order. A line keeps the bytes it was read with, so unknown fields and
    /// malformed lines survive a round trip; blank lines and a missing final newline do not.
    pub fn to_jsonl(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            text.push_str(&line.raw);
            text.push('\n');
        }
        for line in &self.unparsed {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// Insert a parsed line in order. Only a line with the same bytes is a duplicate.
    fn insert(&mut self, line: Line) -> bool {
        let index = self.lines.partition_point(|known| *known < line);
        if self.lines.get(index) == Some(&line) {
            return false;
        }
        self.lines.insert(index, line);
        true
    }

    fn insert_unparsed(&mut self, line: String) {
        let index = self.unparsed.partition_point(|known| *known < line);
        if self.unparsed.get(index) != Some(&line) {
            self.unparsed.insert(index, line);
        }
    }
}
