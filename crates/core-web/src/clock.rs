//! The wall clock, without ever calling a panic-on-wasm time source.
//!
//! `SystemTime::now` and `Instant::now` panic on `wasm32-unknown-unknown`, so this module is
//! the only place in `core-web` that touches the clock. Native builds read `SystemTime`; the
//! wasm build reads `js_sys::Date::now`, which the browser supports everywhere. Everything
//! else derives from `now_unix_secs`, so no other module can accidentally call a banned API.

use time::OffsetDateTime;

/// Seconds since the Unix epoch, from the platform wall clock.
#[cfg(target_arch = "wasm32")]
pub fn now_unix_secs() -> i64 {
    // Date::now is milliseconds since the epoch as an f64. Whole seconds fit an i64 until the
    // year 292 billion, and the fractional part only ever rounds down.
    (js_sys::Date::now() / 1000.0) as i64
}

/// Seconds since the Unix epoch, from the platform wall clock.
#[cfg(not(target_arch = "wasm32"))]
pub fn now_unix_secs() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};

    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_secs() as i64,
        // A clock before 1970 is a broken clock; clamp it so every caller stays in range.
        Err(error) => -(error.duration().as_secs() as i64),
    }
}

/// The current instant in UTC.
pub fn now_utc() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(now_unix_secs()).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// Today's date in UTC. The web app has no timezone database yet, so UTC is the only date it
/// can name.
pub fn today_utc() -> time::Date {
    now_utc().date()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_moves_forward_and_lands_this_century() {
        let first = now_unix_secs();
        assert!(
            (1_600_000_000..=4_100_000_000).contains(&first),
            "unexpected wall clock: {first}"
        );

        let utc = now_utc();
        assert_eq!(utc.unix_timestamp(), first);
        assert_eq!(utc.date(), today_utc());
    }
}
