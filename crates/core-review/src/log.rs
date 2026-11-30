use std::collections::BTreeMap;
use std::fmt;

use time::OffsetDateTime;

use crate::CardId;
use crate::record::Record;
use crate::scheduler::{CardState, Scheduler};

/// A line of `.app/study/reviews.jsonl` that is not a record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineProblem {
    /// One-based line number, so an editor can jump to it.
    pub line: usize,
    /// Why the line was skipped.
    pub message: String,
}

impl fmt::Display for LineProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// Records that claim the same review: same card, same instant, same device, different content.
///
/// Two devices have separate clocks, so this is a genuine ambiguity. The log keeps every record;
/// the app decides whether to keep both ratings or show the collision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The card both records name.
    pub card_id: String,
    /// The instant both records claim.
    pub ts: OffsetDateTime,
    /// The device both records name.
    pub device: String,
    /// The records, in log order, at least two.
    pub records: Vec<Record>,
}

/// The review history of a vault, in one canonical order.
///
/// The log is append-only on disk: a review adds one line and existing lines are never rewritten.
/// In memory a log is a set of records sorted by [`Record`]'s order, which makes
/// [`merge`](Self::merge) commutative and idempotent: merging two devices' logs gives the same
/// bytes whichever device merges first, and merging a log into itself changes nothing.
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
/// );
/// let again = Record::new(
///     "Note.md#^c-1",
///     datetime!(2025-01-02 18:30 UTC),
///     Rating::Again,
///     "phone",
/// );
///
/// let mut laptop = ReviewLog::new();
/// laptop.push(good);
/// let mut phone = ReviewLog::new();
/// phone.push(again);
///
/// laptop.merge(&phone);
/// assert_eq!(laptop.len(), 2);
/// assert_eq!(laptop.records()[0].device, "laptop");
/// assert_eq!(laptop.records()[1].device, "phone");
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewLog {
    records: Vec<Record>,
}

impl ReviewLog {
    /// An empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of records.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the log holds no records.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The records in canonical order.
    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Read a log file. Blank lines are skipped, a malformed line is skipped and reported.
    ///
    /// The first line may start with a byte-order mark. Unknown JSON fields are ignored, so a log
    /// written by a newer version still loads. A repeated record, a retry of the same review, is
    /// folded into one.
    pub fn parse(text: &str) -> (Self, Vec<LineProblem>) {
        let mut log = Self::new();
        let mut problems = Vec::new();

        for (index, line) in text.lines().enumerate() {
            let line = line.trim_start_matches('\u{feff}').trim();
            if line.is_empty() {
                continue;
            }
            match serde_json::from_str::<Record>(line) {
                Ok(record) => {
                    log.push(record);
                }
                Err(error) => problems.push(LineProblem {
                    line: index + 1,
                    message: error.to_string(),
                }),
            }
        }

        (log, problems)
    }

    /// Add a record, keeping the log ordered. Returns `false` for an exact duplicate, which is a
    /// retry of the same review rather than a new event.
    pub fn push(&mut self, record: Record) -> bool {
        let index = self.records.partition_point(|known| known < &record);
        if self.records.get(index) == Some(&record) {
            return false;
        }
        self.records.insert(index, record);
        true
    }

    /// Add every record of `other`, dropping exact duplicates and keeping conflicting ones.
    ///
    /// Merging is a union followed by the canonical sort, so `a.merge(b)` and `b.merge(a)` produce
    /// the same log and merging the same log twice adds nothing.
    pub fn merge(&mut self, other: &Self) {
        let mut merged = Vec::with_capacity(self.records.len() + other.records.len());
        merged.extend_from_slice(&self.records);
        merged.extend_from_slice(&other.records);
        merged.sort();
        merged.dedup();
        self.records = merged;
    }

    /// Groups of records that claim the same review with different content.
    pub fn conflicts(&self) -> Vec<Conflict> {
        self.records
            .chunk_by(|left, right| left.identity() == right.identity())
            .filter(|group| group.len() > 1)
            .map(|group| Conflict {
                card_id: group[0].card_id.clone(),
                ts: group[0].ts,
                device: group[0].device.clone(),
                records: group.to_vec(),
            })
            .collect()
    }

    /// Replay the log into one state per reviewed card.
    ///
    /// Records are replayed in canonical order, so the result depends on the recorded instants,
    /// not on which device wrote them first or how the file was ordered. Cards with no records are
    /// absent: they are new. A [`Conflict`] contributes both of its records, in that same order.
    pub fn rebuild(&self, scheduler: &Scheduler) -> BTreeMap<CardId, CardState> {
        let mut states: BTreeMap<CardId, CardState> = BTreeMap::new();
        for record in &self.records {
            let previous = states.get(&record.card_id).copied();
            let state = scheduler.review(previous.as_ref(), record.rating, record.ts);
            states.insert(record.card_id.clone(), state);
        }
        states
    }

    /// The whole log as it is written to disk, one record per line.
    pub fn to_jsonl(&self) -> String {
        let mut text = String::new();
        for record in &self.records {
            text.push_str(&record.to_jsonl());
        }
        text
    }
}
