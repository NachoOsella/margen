use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::rating::Rating;

/// One review, as stored in one line of `.app/study/reviews.jsonl`.
///
/// ```
/// use core_review::{Rating, Record};
/// use time::macros::datetime;
///
/// let record = Record::new("Pitches.md#^c-3f9a", datetime!(2025-01-01 09:00 UTC), Rating::Good, "laptop")
///     .with_elapsed_ms(4_200);
/// assert_eq!(
///     record.to_jsonl(),
///     "{\"card_id\":\"Pitches.md#^c-3f9a\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":3,\"device\":\"laptop\",\"elapsed_ms\":4200}\n",
/// );
/// ```
///
/// `ts` is UTC; a record read with another offset is converted, so two devices that log the same
/// instant write the same bytes. `elapsed_ms` is optional: a quick review or a mock exam may not
/// measure how long the card was on screen, and `null` is not the same as zero milliseconds.
///
/// Records order by `ts`, then `card_id`, then `device`, then `rating`, then `elapsed_ms`. That is
/// the order [`ReviewLog`](crate::ReviewLog) keeps, and the order
/// [`rebuild`](crate::ReviewLog::rebuild) replays in.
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
}

impl Record {
    /// A record without a measured duration.
    pub fn new(
        card_id: impl Into<String>,
        ts: OffsetDateTime,
        rating: Rating,
        device: impl Into<String>,
    ) -> Self {
        Self {
            card_id: card_id.into(),
            ts: ts.to_offset(time::UtcOffset::UTC),
            rating,
            device: device.into(),
            elapsed_ms: None,
        }
    }

    /// The same record with the time the card was on screen.
    pub fn with_elapsed_ms(mut self, elapsed_ms: u64) -> Self {
        self.elapsed_ms = Some(elapsed_ms);
        self
    }

    /// What makes two reviews the same event: the card, the instant and the device.
    ///
    /// Two devices cannot review the same card at the same instant, so a repeated identity is
    /// either a retry of one review or a clock collision.
    /// [`ReviewLog::merge`](crate::ReviewLog::merge) drops the first as a duplicate and reports
    /// the second as a [`Conflict`](crate::Conflict).
    pub fn identity(&self) -> (&str, OffsetDateTime, &str) {
        (&self.card_id, self.ts, &self.device)
    }

    /// The line this record occupies in the log, ending with a newline.
    ///
    /// # Panics
    ///
    /// If the timestamp falls outside RFC 3339's four-digit years. A review timestamp comes from
    /// the device clock, so this only happens to a hand-built record.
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
        )
            .cmp(&(
                &other.ts,
                &other.card_id,
                &other.device,
                other.rating,
                other.elapsed_ms,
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
    use time::format_description::well_known::Rfc3339;

    pub fn serialize<S: Serializer>(ts: &OffsetDateTime, serializer: S) -> Result<S::Ok, S::Error> {
        let formatted = ts
            .to_offset(time::UtcOffset::UTC)
            .format(&Rfc3339)
            .map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(&formatted)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<OffsetDateTime, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let parsed = OffsetDateTime::parse(&raw, &Rfc3339).map_err(serde::de::Error::custom)?;
        Ok(parsed.to_offset(time::UtcOffset::UTC))
    }
}
