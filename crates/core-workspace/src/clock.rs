//! Deterministic wall-clock dates for daily notes and template variables.
//!
//! Workspace operations take a [`Timestamp`] instead of reading the system clock, so the caller
//! decides what "today" is. The timestamp carries the local UTC offset the platform reports; dates
//! and times are formatted from that wall clock, which is what names daily notes around midnight.

use std::time::{SystemTime, UNIX_EPOCH};

const SECONDS_PER_DAY: i64 = 86_400;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const WEEKDAYS_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Longest first so `MMMM` wins over `MMM`, and `dddd` over `ddd`.
const DATE_TOKENS: [&str; 10] = [
    "YYYY", "MMMM", "dddd", "MMM", "ddd", "YY", "MM", "DD", "M", "D",
];

/// A point in time plus the local offset used to name daily notes and render templates.
///
/// Build one from the platform clock and add its UTC offset, which the platform supplies:
///
/// ```
/// use std::time::{SystemTime, UNIX_EPOCH};
/// use core_workspace::Timestamp;
///
/// let now = Timestamp::from_system_time(SystemTime::now()).with_utc_offset_seconds(3600);
/// assert_eq!(now.format_date("YYYY-MM-DD").len(), 10);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timestamp {
    unix_seconds: i64,
    utc_offset_seconds: i32,
}

impl Timestamp {
    /// A UTC instant.
    pub fn from_unix_seconds(seconds: i64) -> Self {
        Self {
            unix_seconds: seconds,
            utc_offset_seconds: 0,
        }
    }

    /// The instant a [`SystemTime`] names, in UTC. Times before 1970 map to the epoch.
    pub fn from_system_time(time: SystemTime) -> Self {
        let seconds = time
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as i64);
        Self::from_unix_seconds(seconds)
    }

    /// Shifts the wall clock used for formatting, in seconds east of UTC.
    ///
    /// The platform layer passes its local offset. Values outside the real-world range are
    /// accepted and simply shift the formatted date further.
    pub fn with_utc_offset_seconds(mut self, offset_seconds: i32) -> Self {
        self.utc_offset_seconds = offset_seconds;
        self
    }

    /// Seconds since the Unix epoch, without the local offset.
    pub fn unix_seconds(self) -> i64 {
        self.unix_seconds
    }

    /// The formatting offset, in seconds east of UTC.
    pub fn utc_offset_seconds(self) -> i32 {
        self.utc_offset_seconds
    }

    /// Formats the date with the moment tokens daily notes and templates use.
    ///
    /// Supported tokens: `YYYY`, `YY`, `MMMM`, `MMM`, `MM`, `M`, `DD`, `D`, `dddd` and `ddd`.
    /// Text between brackets, such as `[Daily]`, is copied verbatim. Everything else, including
    /// an unknown token such as `Q`, is copied as written, as moment does. This is the subset of
    /// moment formatting that daily notes and templates need, not a full moment implementation.
    pub fn format_date(self, format: &str) -> String {
        let civil = self.civil();
        let mut formatted = String::with_capacity(format.len() + 8);
        let mut rest = format;
        while let Some(character) = rest.chars().next() {
            if character == '[' {
                let after = &rest[1..];
                if let Some(end) = after.find(']') {
                    formatted.push_str(&after[..end]);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            let mut matched = false;
            for token in DATE_TOKENS {
                if rest.starts_with(token) {
                    civil.push_token(token, &mut formatted);
                    rest = &rest[token.len()..];
                    matched = true;
                    break;
                }
            }
            if !matched {
                formatted.push(character);
                rest = &rest[character.len_utf8()..];
            }
        }
        formatted
    }

    /// Formats the local time as `HH:mm`, the default for `{{time}}`.
    pub fn format_time(self) -> String {
        let civil = self.civil();
        format!("{:02}:{:02}", civil.hour, civil.minute)
    }

    fn civil(self) -> Civil {
        let local = self.unix_seconds + i64::from(self.utc_offset_seconds);
        let days = local.div_euclid(SECONDS_PER_DAY);
        let seconds = local.rem_euclid(SECONDS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        Civil {
            year,
            month,
            day,
            hour: (seconds / 3_600) as u32,
            minute: (seconds % 3_600 / 60) as u32,
            // 1970-01-01 was a Thursday, and Monday is the first name in the table.
            weekday: (days + 3).rem_euclid(7) as usize,
        }
    }
}

struct Civil {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    weekday: usize,
}

impl Civil {
    fn push_token(&self, token: &str, out: &mut String) {
        match token {
            "YYYY" => out.push_str(&format!("{:04}", self.year)),
            "YY" => out.push_str(&format!("{:02}", self.year.rem_euclid(100))),
            "MMMM" => out.push_str(MONTHS[self.month as usize - 1]),
            "MMM" => out.push_str(MONTHS_SHORT[self.month as usize - 1]),
            "MM" => out.push_str(&format!("{:02}", self.month)),
            "M" => out.push_str(&self.month.to_string()),
            "DD" => out.push_str(&format!("{:02}", self.day)),
            "D" => out.push_str(&self.day.to_string()),
            "dddd" => out.push_str(WEEKDAYS[self.weekday]),
            "ddd" => out.push_str(WEEKDAYS_SHORT[self.weekday]),
            _ => {}
        }
    }
}

/// Converts days since 1970-01-01 to a proleptic Gregorian date, using Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = (days - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_unix_seconds(seconds)
    }

    #[test]
    fn formats_the_epoch_and_weekday_names() {
        let epoch = at(0);
        assert_eq!(epoch.format_date("YYYY-MM-DD"), "1970-01-01");
        assert_eq!(
            epoch.format_date("dddd, MMMM D, YYYY"),
            "Thursday, January 1, 1970"
        );
        assert_eq!(epoch.format_date("ddd DD MMM YY"), "Thu 01 Jan 70");
        assert_eq!(epoch.format_time(), "00:00");
    }

    #[test]
    fn formats_a_known_afternoon() {
        // 2001-02-03T04:05:06Z, a Saturday.
        let now = at(981_173_106);
        assert_eq!(now.format_date("YYYY-MM-DD"), "2001-02-03");
        assert_eq!(now.format_date("dddd"), "Saturday");
        assert_eq!(now.format_date("ddd, MMMM D"), "Sat, February 3");
        assert_eq!(now.format_time(), "04:05");
    }

    #[test]
    fn handles_leap_days_and_month_boundaries() {
        assert_eq!(at(1_709_208_000).format_date("YYYY-MM-DD"), "2024-02-29");
        assert_eq!(at(1_709_208_000).format_date("dddd"), "Thursday");
        assert_eq!(at(946_684_799).format_date("YYYY-MM-DD"), "1999-12-31");
        assert_eq!(at(-1).format_date("YYYY-MM-DD"), "1969-12-31");
    }

    #[test]
    fn shifts_the_wall_clock_with_the_local_offset() {
        let utc = at(0);
        assert_eq!(
            utc.with_utc_offset_seconds(3_600).format_date("YYYY-MM-DD"),
            "1970-01-01"
        );
        assert_eq!(utc.with_utc_offset_seconds(3_600).format_time(), "01:00");
        assert_eq!(
            utc.with_utc_offset_seconds(-3_600)
                .format_date("YYYY-MM-DD"),
            "1969-12-31"
        );
        assert_eq!(
            utc.with_utc_offset_seconds(3_600).unix_seconds(),
            utc.unix_seconds()
        );
    }

    #[test]
    fn leaves_unknown_tokens_and_text_as_written() {
        assert_eq!(at(0).format_date("YYYY QQQ D"), "1970 QQQ 1");
        assert_eq!(at(0).format_date("YYYY年MM月DD日"), "1970年01月01日");
        assert_eq!(at(0).format_date(""), "");
    }

    #[test]
    fn copies_bracketed_text_verbatim() {
        assert_eq!(at(0).format_date("[Daily]/YYYY-MM-DD"), "Daily/1970-01-01");
        assert_eq!(at(981_173_106).format_date("[YYYY] YYYY"), "YYYY 2001");
        assert_eq!(at(0).format_date("[unclosed"), "[unclosed");
        assert_eq!(at(0).format_date("[]YYYY"), "1970");
    }

    #[test]
    fn maps_system_times_before_the_epoch_to_the_epoch() {
        let before = SystemTime::UNIX_EPOCH - std::time::Duration::from_secs(60);
        assert_eq!(
            Timestamp::from_system_time(before),
            Timestamp::from_unix_seconds(0)
        );
        assert_eq!(
            Timestamp::from_system_time(SystemTime::UNIX_EPOCH),
            Timestamp::from_unix_seconds(0)
        );
    }
}
