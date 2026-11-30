use std::collections::BTreeMap;
use std::fmt;

use time::OffsetDateTime;

use crate::CardId;
use crate::record::Record;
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

/// Records that claim the same review with different content: same id, any field different.
///
/// Two devices have separate clocks and separate randomness, so this is a genuine ambiguity. The
/// log keeps every record; the app decides whether to keep both ratings or show the collision.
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
    /// The records, in log order, at least two.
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
/// know and lines that do not parse, so writing it back loses no line. In memory it is sorted by
/// the timestamp each review recorded, which makes [`merge`](Self::merge) commutative and
/// idempotent: merging two devices' logs gives the same bytes whichever device merges first, and
/// merging a log into itself changes nothing. Sorting means writing a log back can move a line;
/// the bytes of every line stay as they were.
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
/// );
/// let again = Record::new(
///     "Note.md#^c-1",
///     datetime!(2025-01-02 18:30 UTC),
///     Rating::Again,
///     "phone",
///     "1f2e3d4c5b6a79880716253443526170",
/// );
///
/// let mut laptop = ReviewLog::new();
/// laptop.push(good);
/// let mut phone = ReviewLog::new();
/// phone.push(again);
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

    /// Number of review records in the log.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether the log holds no review records. It may still hold lines that did not parse.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The records in canonical order: by the timestamp each review recorded, then by card,
    /// device, rating, duration and id.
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
    /// ignored when parsing and kept when writing. Line endings are normalized to `\n`. A retried
    /// review, the same id and the same fields, is folded into one.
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

    /// Add a record, writing it in canonical form. Returns `false` for a record already in the
    /// log, which is a retry of the same review rather than a new event.
    pub fn push(&mut self, record: Record) -> bool {
        let raw = record.to_jsonl();
        self.insert(Line::new(record, raw.trim_end_matches('\n').to_string()))
    }

    /// Add every line of `other`, dropping retries and keeping collisions and unparsed lines.
    ///
    /// Merging is a union followed by the canonical sort, so `a.merge(b)` and `b.merge(a)` produce
    /// the same log and merging the same log twice adds nothing. When the same review arrives
    /// twice with different bytes, the first line in byte order wins, so both devices agree on
    /// what to write.
    pub fn merge(&mut self, other: &Self) {
        self.lines.extend_from_slice(&other.lines);
        self.lines.sort();
        self.lines
            .dedup_by(|later, earlier| later.record == earlier.record);

        self.unparsed.extend_from_slice(&other.unparsed);
        self.unparsed.sort();
        self.unparsed.dedup();
    }

    /// Groups of records that claim the same id with different content.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut by_id: BTreeMap<&str, Vec<&Record>> = BTreeMap::new();
        for record in self.records() {
            if let Some(id) = record.review_id() {
                by_id.entry(id).or_default().push(record);
            }
        }

        by_id
            .into_iter()
            .filter(|(_, records)| records.len() > 1)
            .map(|(id, records)| Conflict {
                id: id.to_string(),
                card_id: records[0].card_id.clone(),
                ts: records[0].ts,
                device: records[0].device.clone(),
                records: records.into_iter().cloned().collect(),
            })
            .collect()
    }

    /// Replay the log into one state per reviewed card.
    ///
    /// Records are replayed in the order they were recorded, so a review replayed from a device
    /// whose clock ran ahead of another's lands where its timestamp says, not where the sync
    /// order says. That is the clock skew limitation: two records for one card whose clocks
    /// disagree replay in the wrong order, and the recovered state is approximate. Cards with no
    /// records are absent: they are new. A [`Conflict`] contributes both of its records, in that
    /// same order.
    pub fn rebuild(&self, scheduler: &Scheduler) -> BTreeMap<CardId, CardState> {
        let mut states: BTreeMap<CardId, CardState> = BTreeMap::new();
        for record in self.records() {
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

    /// Insert a parsed line in order. A record already in the log is a retry of the same review;
    /// the smaller bytes win, so every device writes the same line.
    fn insert(&mut self, line: Line) -> bool {
        let index = self
            .lines
            .partition_point(|known| known.record < line.record);
        match self.lines.get(index) {
            Some(known) if known.record == line.record => {
                if line.raw < known.raw {
                    self.lines[index] = line;
                    return true;
                }
                false
            }
            _ => {
                self.lines.insert(index, line);
                true
            }
        }
    }

    fn insert_unparsed(&mut self, line: String) {
        let index = self.unparsed.partition_point(|known| *known < line);
        if self.unparsed.get(index) != Some(&line) {
            self.unparsed.insert(index, line);
        }
    }
}
