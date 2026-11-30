use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::rating::Rating;

/// Earliest year a review can be recorded in, after converting to UTC.
pub const MIN_REVIEW_YEAR: i32 = 1970;

/// Latest year a review can be recorded in, after converting to UTC.
pub const MAX_REVIEW_YEAR: i32 = 9999;

/// A review timestamp outside [`MIN_REVIEW_YEAR`] through [`MAX_REVIEW_YEAR`] in UTC.
///
/// The range keeps every stored timestamp inside what RFC 3339 can write and what day arithmetic
/// can add an interval to, so no later step has to guess or panic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimestampError {
    /// The instant as it was given, before the UTC conversion.
    pub ts: OffsetDateTime,
}

impl fmt::Display for TimestampError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the review time {} is outside {MIN_REVIEW_YEAR} through {MAX_REVIEW_YEAR} in UTC",
            self.ts
        )
    }
}

impl std::error::Error for TimestampError {}

/// One review, as stored in one line of `.app/study/reviews.jsonl`.
///
/// ```
/// use core_review::{Rating, Record};
/// use time::macros::datetime;
///
/// let record = Record::new(
///     "Pitches.md#^c-3f9a",
///     datetime!(2025-01-01 09:00 UTC),
///     Rating::Good,
///     "laptop",
///     "9f2c4b1e8a7d6350c1b2a3d4e5f60718",
/// )
/// .expect("a review this year")
/// .with_elapsed_ms(4_200);
/// assert_eq!(
///     record.to_jsonl().expect("serializes"),
///     "{\"card_id\":\"Pitches.md#^c-3f9a\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":3,\"device\":\"laptop\",\"elapsed_ms\":4200,\"id\":\"9f2c4b1e8a7d6350c1b2a3d4e5f60718\"}\n",
/// );
/// ```
///
/// `ts` is UTC, from [`MIN_REVIEW_YEAR`] through [`MAX_REVIEW_YEAR`], whatever offset it was given
/// with. Both [`Record::new`] and [`Record::to_jsonl`] reject anything else instead of adjusting
/// it, so a stored timestamp always means the instant it printed.
///
/// `elapsed_ms` is optional: a quick review or a mock exam may not measure how long the card was
/// on screen, and `null` is not the same as zero milliseconds.
///
/// # Identity
///
/// A review is identified by [`Record::id`], a random value the caller generates once per review.
/// The id is what makes a merge safe: two devices retrying the same review write the same id, and
/// two records that share an id but differ in any known field are a collision that the log keeps
/// and reports. Records written before ids existed carry an empty id; for those the identity stays
/// `(card_id, ts, device, rating, elapsed_ms)`, which can never collide.
///
/// Records order by `ts`, then `card_id`, then `device`, then `rating`, then `elapsed_ms`, then
/// `id`. That is the order [`ReviewLog`](crate::ReviewLog) keeps and the order
/// [`rebuild`](crate::ReviewLog::rebuild) replays in: by the timestamp each review recorded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Stable card identifier, unrelated to the card's text.
    pub card_id: String,
    /// When the review happened, in UTC.
    #[serde(with = "utc")]
    pub ts: OffsetDateTime,
    /// How well the card was recalled.
    pub rating: Rating,
    /// Which device recorded the review; a short stable name, not a machine or account id.
    pub device: String,
    /// How long the card was on screen, when the review screen measured it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// Random identity of this review, 32 hex digits. Empty in records written before ids.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
}

impl Record {
    /// A record without a measured duration.
    ///
    /// Fails when `ts`, converted to UTC, falls outside [`MIN_REVIEW_YEAR`] through
    /// [`MAX_REVIEW_YEAR`].
    ///
    /// `id` is the review's random identity. The app generates it once, with the same randomness
    /// it already needs, for example 128 bits from `getrandom` (the `wasm_js` backend in the
    /// browser) or from the timestamp, a counter and the device name; the crate only stores it.
    /// Two devices must not reuse an id for different reviews, and a retry must reuse the id.
    pub fn new(
        card_id: impl Into<String>,
        ts: OffsetDateTime,
        rating: Rating,
        device: impl Into<String>,
        id: impl Into<String>,
    ) -> Result<Self, TimestampError> {
        Ok(Self {
            card_id: card_id.into(),
            ts: utc::accepted(ts).ok_or(TimestampError { ts })?,
            rating,
            device: device.into(),
            elapsed_ms: None,
            id: id.into(),
        })
    }

    /// The same record with the time the card was on screen.
    pub fn with_elapsed_ms(mut self, elapsed_ms: u64) -> Self {
        self.elapsed_ms = Some(elapsed_ms);
        self
    }

    /// The review's id, or `None` in a record written before ids existed.
    ///
    /// Two devices cannot review the same card at the same instant, so a repeated id is either a
    /// retry of one review or a clock collision. [`ReviewLog::merge`](crate::ReviewLog::merge)
    /// keeps both lines and [`ReviewLog::conflicts`](crate::ReviewLog::conflicts) reports the
    /// collision. A legacy record has no id; its identity is the whole record, so a legacy record
    /// can never collide.
    pub fn review_id(&self) -> Option<&str> {
        if self.id.is_empty() {
            None
        } else {
            Some(self.id.as_str())
        }
    }

    /// The line this record occupies in the log, ending with a newline.
    ///
    /// # Errors
    ///
    /// When the timestamp is outside the accepted range, which only a record built by hand can be:
    /// [`Record::new`] rejects those.
    pub fn to_jsonl(&self) -> Result<String, TimestampError> {
        let mut line = serde_json::to_string(self).map_err(|_| TimestampError { ts: self.ts })?;
        line.push('\n');
        Ok(line)
    }
}

impl Ord for Record {
    fn cmp(&self, other: &Self) -> Ordering {
        (
            &self.ts,
            &self.card_id,
            &self.device,
            self.rating,
            self.elapsed_ms,
            &self.id,
        )
            .cmp(&(
                &other.ts,
                &other.card_id,
                &other.device,
                other.rating,
                other.elapsed_ms,
                &other.id,
            ))
    }
}

impl PartialOrd for Record {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// RFC 3339 in UTC. Formats with a `Z` suffix and accepts any offset when reading.
mod utc {
    use serde::{Deserialize, Deserializer, Serializer};
    use time::OffsetDateTime;
    use time::UtcOffset;
    use time::format_description::well_known::Rfc3339;

    use super::{MAX_REVIEW_YEAR, MIN_REVIEW_YEAR};

    /// The instant in UTC when it lies in the accepted range.
    pub(super) fn accepted(ts: OffsetDateTime) -> Option<OffsetDateTime> {
        let utc = ts.checked_to_offset(UtcOffset::UTC)?;
        (MIN_REVIEW_YEAR..=MAX_REVIEW_YEAR)
            .contains(&utc.year())
            .then_some(utc)
    }

    pub fn serialize<S: Serializer>(ts: &OffsetDateTime, serializer: S) -> Result<S::Ok, S::Error> {
        let utc = accepted(*ts).ok_or_else(|| {
            serde::ser::Error::custom(format!(
                "{ts} is outside {MIN_REVIEW_YEAR} through {MAX_REVIEW_YEAR} in UTC"
            ))
        })?;
        let formatted = utc.format(&Rfc3339).map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(&formatted)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<OffsetDateTime, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let parsed = OffsetDateTime::parse(&raw, &Rfc3339).map_err(serde::de::Error::custom)?;
        accepted(parsed).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "{raw} is outside {MIN_REVIEW_YEAR} through {MAX_REVIEW_YEAR} in UTC"
            ))
        })
    }
}
