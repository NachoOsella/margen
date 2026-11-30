use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, UtcOffset};

use crate::rating::Rating;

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
/// .with_elapsed_ms(4_200);
/// assert_eq!(
///     record.to_jsonl(),
///     "{\"card_id\":\"Pitches.md#^c-3f9a\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":3,\"device\":\"laptop\",\"elapsed_ms\":4200,\"id\":\"9f2c4b1e8a7d6350c1b2a3d4e5f60718\"}\n",
/// );
/// ```
///
/// `ts` is UTC; a record read with another offset is converted when UTC can express it. `elapsed_ms`
/// is optional: a quick review or a mock exam may not measure how long the card was on screen, and
/// `null` is not the same as zero milliseconds.
///
/// # Identity
///
/// A review is identified by [`Record::id`], a random value the caller generates once per review.
/// The id is what makes a merge safe: two devices retrying the same review write the same id, and
/// two records that share an id but differ in any other field are a collision that the log keeps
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
    ) -> Self {
        Self {
            card_id: card_id.into(),
            // A timestamp at the very end of `time`'s range cannot move into UTC; keep its offset
            // rather than panicking, which keeps every review the clock can produce storable.
            ts: ts.checked_to_offset(UtcOffset::UTC).unwrap_or(ts),
            rating,
            device: device.into(),
            elapsed_ms: None,
            id: id.into(),
        }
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
    /// drops the retry and reports the collision as a [`Conflict`](crate::Conflict). A legacy
    /// record has no id; its identity is the whole record, so a legacy record can never collide.
    pub fn review_id(&self) -> Option<&str> {
        if self.id.is_empty() {
            None
        } else {
            Some(self.id.as_str())
        }
    }

    /// The line this record occupies in the log, ending with a newline.
    ///
    /// # Panics
    ///
    /// If the timestamp's year falls outside RFC 3339's four digits. A review timestamp comes from
    /// the device clock; only a hand-built record reaches this.
    pub fn to_jsonl(&self) -> String {
        let mut line =
            serde_json::to_string(self).expect("a review record always serializes as JSON");
        line.push('\n');
        line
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

    pub fn serialize<S: Serializer>(ts: &OffsetDateTime, serializer: S) -> Result<S::Ok, S::Error> {
        // The UTC form of a timestamp at the end of `time`'s range needs a day `time` cannot
        // express. Keeping the caller's offset writes a line a reader can still parse.
        let ts = ts.checked_to_offset(UtcOffset::UTC).unwrap_or(*ts);
        let formatted = ts.format(&Rfc3339).map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(&formatted)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<OffsetDateTime, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let parsed = OffsetDateTime::parse(&raw, &Rfc3339).map_err(serde::de::Error::custom)?;
        // An offset can push a boundary timestamp past the range UTC can express. Rejecting the
        // line keeps it in the log untouched instead of panicking on a corrupt or hostile file.
        parsed
            .checked_to_offset(UtcOffset::UTC)
            .ok_or_else(|| serde::de::Error::custom(format!("{raw} is outside the range of UTC")))
    }
}
