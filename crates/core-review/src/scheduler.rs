use time::{Date, Duration, OffsetDateTime, Time, UtcOffset};

use crate::rating::Rating;

/// Desired retention when the caller does not ask for another one.
pub const DEFAULT_RETENTION: f64 = 0.9;

/// Longest interval the scheduler hands out, in days. Anki uses the same cap.
pub const MAX_INTERVAL_DAYS: u32 = 36500;

/// Smallest stability, in days, that FSRS keeps. Below it a card is considered forgotten; without
/// the floor a long run of Again reviews drives stability toward zero and the forgetting curve
/// divides by it.
pub const MIN_STABILITY_DAYS: f64 = 0.01;

/// Largest stability, in days, that FSRS keeps.
pub const MAX_STABILITY_DAYS: f64 = MAX_INTERVAL_DAYS as f64;

/// The forgetting curve's decay. FSRS-5 fixes it; FSRS-6 learns it from the review history.
const DECAY: f64 = -0.5;

/// `0.9^(1 / DECAY) - 1`, written as the exact fraction so it is constant. With it, a card whose
/// elapsed days equal its stability has retrievability `0.9`.
const FACTOR: f64 = 19.0 / 81.0;

/// FSRS-5 default weights, the published 19-value vector that ships with Anki and py-fsrs 5.
const WEIGHTS: [f64; 19] = [
    0.40255,  // initial stability after Again
    1.18385,  // initial stability after Hard
    3.173,    // initial stability after Good
    15.69105, // initial stability after Easy
    7.1949,   // initial difficulty base
    0.5345,   // initial difficulty slope over the rating
    1.4604,   // difficulty change per rating step
    0.0046,   // weight of the mean reversion toward the Easy difficulty
    1.54575,  // recall stability growth
    0.1192,   // recall stability decay with previous stability
    1.01925,  // recall stability sensitivity to retrievability
    1.9395,   // lapse stability base
    0.11,     // lapse stability difficulty exponent
    0.29605,  // lapse stability previous-stability exponent
    2.2698,   // lapse stability sensitivity to retrievability
    0.2315,   // Hard penalty on recall stability
    2.9898,   // Easy bonus on recall stability
    0.51655,  // short-term stability gain per rating step
    0.6621,   // short-term stability baseline
];

/// Scheduling state of one card, derived from the review log.
///
/// A card without a state has never been reviewed; it is new. Everything here is a function of
/// the log, so it can always be rebuilt and never needs its own file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardState {
    /// FSRS stability: days until retrievability falls to 90%.
    pub stability: f64,
    /// FSRS difficulty, from 1 (easy) to 10 (hard).
    pub difficulty: f64,
    /// How many times the card was reviewed.
    pub reps: u32,
    /// How many of those reviews rated it Again after the first one.
    pub lapses: u32,
    /// When the card is due again.
    pub due: OffsetDateTime,
    /// When it was last reviewed.
    pub last_review: OffsetDateTime,
}

impl CardState {
    /// Days between the last review and the next one.
    pub fn interval_days(&self) -> i64 {
        (self.due - self.last_review).whole_days()
    }

    /// Probability that the card is recalled at `now`, from 0 to 1.
    pub fn retrievability(&self, now: OffsetDateTime) -> f64 {
        retrievability(
            elapsed_days(self.last_review, now).max(0) as f64,
            self.stability,
        )
    }
}

/// FSRS-5 with fixed default weights and a configurable desired retention.
///
/// ```
/// use core_review::{Rating, Scheduler};
/// use time::macros::datetime;
///
/// let scheduler = Scheduler::new();
/// let state = scheduler.review(None, Rating::Good, datetime!(2025-01-01 09:00 UTC));
/// assert_eq!(state.interval_days(), 3);
/// assert_eq!(state.reps, 1);
/// assert_eq!(state.due, datetime!(2025-01-04 09:00 UTC));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scheduler {
    desired_retention: f64,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self {
            desired_retention: DEFAULT_RETENTION,
        }
    }
}

impl Scheduler {
    /// A scheduler that targets 90% retention.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same scheduler targeting `retention`, clamped to the 70% to 99% range FSRS supports.
    /// A NaN falls back to [`DEFAULT_RETENTION`].
    pub fn with_desired_retention(mut self, retention: f64) -> Self {
        self.desired_retention = if retention.is_nan() {
            DEFAULT_RETENTION
        } else {
            retention.clamp(0.70, 0.99)
        };
        self
    }

    /// The retention this scheduler targets.
    pub fn desired_retention(&self) -> f64 {
        self.desired_retention
    }

    /// The next state of a card rated `rating` at `now`.
    ///
    /// `previous` is `None` for a card's first review. A review timestamped before the previous
    /// one is treated as a same-day review, so an out-of-order record still has a defined effect.
    /// The result depends only on its arguments, so replaying a log twice gives the same schedule.
    ///
    /// Nothing here panics: a timestamp at the very end of `time`'s range keeps its own offset,
    /// and a due date that would leave the range saturates at the last representable instant. The
    /// review log cannot hold either case, because records are checked before they are stored.
    pub fn review(
        &self,
        previous: Option<&CardState>,
        rating: Rating,
        now: OffsetDateTime,
    ) -> CardState {
        let now = now.checked_to_offset(UtcOffset::UTC).unwrap_or(now);
        let (stability, difficulty) = match previous {
            None => (initial_stability(rating), initial_difficulty(rating)),
            Some(state) => {
                let stability = if elapsed_days(state.last_review, now) < 1 {
                    // A second review on the same day, or a review less than a day later: FSRS's
                    // short-term branch, which only moves stability by the rating.
                    short_term_stability(state.stability, rating)
                } else {
                    next_stability(
                        state.difficulty,
                        state.stability,
                        state.retrievability(now),
                        rating,
                    )
                };
                (stability, next_difficulty(state.difficulty, rating))
            }
        };

        let stability = stability.clamp(MIN_STABILITY_DAYS, MAX_STABILITY_DAYS);
        let interval = Duration::days(i64::from(self.interval_days(stability)));
        CardState {
            stability,
            difficulty,
            reps: previous.map_or(1, |state| state.reps + 1),
            lapses: previous.map_or(0, |state| state.lapses + u32::from(rating == Rating::Again)),
            // A review in the last century `time` can express cannot add its interval. The card
            // becomes due at the last representable instant rather than at a date in the past or a
            // panic; no stored record can reach this, since reviews start in 1970.
            due: now
                .checked_add(interval)
                .unwrap_or_else(|| OffsetDateTime::new_utc(Date::MAX, Time::MAX)),
            last_review: now,
        }
    }

    /// Projected whole-day intervals, in Again, Hard, Good, Easy order.
    pub fn preview_intervals(&self, previous: Option<&CardState>, now: OffsetDateTime) -> [u32; 4] {
        [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
            .map(|rating| self.review(previous, rating, now).interval_days().max(1) as u32)
    }

    /// Whole days until a card with `stability` decays to the desired retention.
    pub fn interval_days(&self, stability: f64) -> u32 {
        let days = (stability / FACTOR) * (self.desired_retention.powf(DECAY.recip()) - 1.0);
        let days = days.round();
        if !days.is_finite() {
            return 1;
        }
        days.clamp(1.0, f64::from(MAX_INTERVAL_DAYS)) as u32
    }
}

/// Whole days between two instants, truncated toward zero.
fn elapsed_days(from: OffsetDateTime, to: OffsetDateTime) -> i64 {
    (to - from).whole_days()
}

fn retrievability(elapsed_days: f64, stability: f64) -> f64 {
    (1.0 + FACTOR * elapsed_days / stability).powf(DECAY)
}

fn initial_stability(rating: Rating) -> f64 {
    WEIGHTS[usize::from(rating.level() - 1)].max(0.1)
}

fn initial_difficulty(rating: Rating) -> f64 {
    let step = f64::from(rating.level() - 1);
    clamp_difficulty(WEIGHTS[4] - (WEIGHTS[5] * step).exp() + 1.0)
}

fn next_difficulty(difficulty: f64, rating: Rating) -> f64 {
    let delta = -WEIGHTS[6] * (f64::from(rating.level()) - 3.0);
    let damped = difficulty + (10.0 - difficulty) * delta / 9.0;
    let towards_easy = WEIGHTS[7] * initial_difficulty(Rating::Easy);
    clamp_difficulty(towards_easy + (1.0 - WEIGHTS[7]) * damped)
}

fn short_term_stability(stability: f64, rating: Rating) -> f64 {
    let step = f64::from(rating.level()) - 3.0;
    stability * (WEIGHTS[17] * (step + WEIGHTS[18])).exp()
}

fn next_stability(difficulty: f64, stability: f64, retrievability: f64, rating: Rating) -> f64 {
    if rating == Rating::Again {
        let lapse = WEIGHTS[11]
            * difficulty.powf(-WEIGHTS[12])
            * ((stability + 1.0).powf(WEIGHTS[13]) - 1.0)
            * (WEIGHTS[14] * (1.0 - retrievability)).exp();
        // FSRS-5 caps a lapse at the short-term stability of an Again, so forgetting never
        // lengthens the interval.
        return lapse.min(stability / (WEIGHTS[17] * WEIGHTS[18]).exp());
    }

    let hard_penalty = if rating == Rating::Hard {
        WEIGHTS[15]
    } else {
        1.0
    };
    let easy_bonus = if rating == Rating::Easy {
        WEIGHTS[16]
    } else {
        1.0
    };
    stability
        * (1.0
            + WEIGHTS[8].exp()
                * (11.0 - difficulty)
                * stability.powf(-WEIGHTS[9])
                * (((1.0 - retrievability) * WEIGHTS[10]).exp() - 1.0)
                * hard_penalty
                * easy_bonus)
}

fn clamp_difficulty(difficulty: f64) -> f64 {
    difficulty.clamp(1.0, 10.0)
}
