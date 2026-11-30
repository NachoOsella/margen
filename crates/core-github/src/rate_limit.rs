use crate::http::header;

/// The primary rate limit GitHub reports on a response.
///
/// The headers are `x-ratelimit-limit`, `x-ratelimit-remaining`, `x-ratelimit-used` and
/// `x-ratelimit-reset`. GitHub also sends them on `304 Not Modified`, which does not count toward
/// the limit, so polling a branch with an ETag stays cheap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RateLimit {
    /// Requests allowed per hour.
    pub limit: Option<u64>,
    /// Requests left in the current window.
    pub remaining: Option<u64>,
    /// Requests spent in the current window.
    pub used: Option<u64>,
    /// Unix seconds at which the window resets, as GitHub reports it.
    pub reset: Option<u64>,
}

impl RateLimit {
    /// Reads the rate limit headers of one response.
    ///
    /// Returns `None` when the response carries none of them. A malformed value is ignored, so
    /// one odd header never hides the rest.
    pub fn from_headers(headers: &[(String, String)]) -> Option<Self> {
        if !headers
            .iter()
            .any(|(name, _)| name.to_ascii_lowercase().starts_with("x-ratelimit-"))
        {
            return None;
        }
        let number = |name| header(headers, name).and_then(|value| value.trim().parse().ok());
        Some(Self {
            limit: number("x-ratelimit-limit"),
            remaining: number("x-ratelimit-remaining"),
            used: number("x-ratelimit-used"),
            reset: number("x-ratelimit-reset"),
        })
    }

    /// Whether the window has no requests left.
    pub fn exhausted(&self) -> bool {
        self.remaining == Some(0)
    }
}
