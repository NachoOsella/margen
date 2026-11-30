use std::collections::{BTreeMap, BTreeSet};

use time::Date;

use crate::CardId;
use crate::queue::DEFAULT_NEW_PER_DAY;
use crate::scheduler::{CardState, DEFAULT_RETENTION};

/// Desired retention during the final week before an exam.
pub const EXAM_RETENTION: f64 = 0.95;

/// Length of that final week, in days, counted back from the exam date.
pub const EXAM_WINDOW_DAYS: i64 = 7;

/// How the planner judges a plan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanConfig {
    /// Retention used until the final week starts.
    pub base_retention: f64,
    /// New cards the user is willing to meet on one day.
    pub daily_new_limit: usize,
}

impl Default for PlanConfig {
    fn default() -> Self {
        Self {
            base_retention: DEFAULT_RETENTION,
            daily_new_limit: DEFAULT_NEW_PER_DAY,
        }
    }
}

/// What it takes to cover an exam's cards by its date.
///
/// ```
/// use core_review::{ExamPlan, PlanConfig};
/// use std::collections::BTreeMap;
/// use time::macros::{date, datetime};
///
/// let cards: Vec<String> = (0..340).map(|i| format!("Note{i}.md#^c-1")).collect();
/// let today = date!(2025-01-01);
/// let exam = date!(2025-01-07);
/// let plan = ExamPlan::new(&cards, &BTreeMap::new(), today, exam, PlanConfig::default());
///
/// assert_eq!(plan.days_left(), 6);
/// assert_eq!(plan.new_cards_per_day(), 57);
/// assert!(!plan.is_feasible());
/// assert_eq!(
///     plan.warning().as_deref(),
///     Some("340 new cards in 6 days: 57 per day"),
/// );
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ExamPlan {
    /// The day the plan starts.
    pub today: Date,
    /// The exam.
    pub exam_date: Date,
    /// Cards in the exam's scope.
    pub scope: usize,
    /// Cards in scope that have never been reviewed.
    pub new_cards: usize,
    /// Limits the plan is judged against.
    pub config: PlanConfig,
}

impl ExamPlan {
    /// Plan the cards in `scope` for an exam.
    ///
    /// `scope` is every card the exam covers, `states` the ones already reviewed. A card that is
    /// not in `states` is new.
    pub fn new(
        scope: &[CardId],
        states: &BTreeMap<CardId, CardState>,
        today: Date,
        exam_date: Date,
        config: PlanConfig,
    ) -> Self {
        let cards: BTreeSet<&CardId> = scope.iter().collect();
        let new_cards = cards
            .iter()
            .filter(|id| !states.contains_key(id.as_str()))
            .count();
        Self {
            today,
            exam_date,
            scope: cards.len(),
            new_cards,
            config,
        }
    }

    /// Cards in scope that have already been reviewed.
    pub fn reviewed(&self) -> usize {
        self.scope - self.new_cards
    }

    /// Whole days from today to the exam, never negative.
    pub fn days_left(&self) -> i64 {
        (self.exam_date - self.today).whole_days().max(0)
    }

    /// New cards to introduce each day to cover the scope, rounded up.
    ///
    /// With no days left the remaining cards count as one day's work, which makes the plan
    /// infeasible rather than undefined.
    pub fn new_cards_per_day(&self) -> usize {
        if self.new_cards == 0 {
            return 0;
        }
        self.new_cards.div_ceil(self.days_left().max(1) as usize)
    }

    /// Whether the schedule fits the daily new-card limit.
    pub fn is_feasible(&self) -> bool {
        self.new_cards_per_day() <= self.config.daily_new_limit
    }

    /// The warning to show when the plan misses the deadline, as the PRD words it.
    ///
    /// The app can translate the message: [`ExamPlan::new_cards`],
    /// [`ExamPlan::days_left`] and [`ExamPlan::new_cards_per_day`] carry the same numbers.
    pub fn warning(&self) -> Option<String> {
        if self.is_feasible() {
            return None;
        }
        Some(match self.days_left() {
            0 => format!("{} new cards and the exam is today", self.new_cards),
            days => format!(
                "{} new cards in {days} days: {} per day",
                self.new_cards,
                self.new_cards_per_day()
            ),
        })
    }

    /// Retention to schedule with on `date`.
    ///
    /// The last [`EXAM_WINDOW_DAYS`] days before the exam, and the exam day itself, raise the
    /// target to [`EXAM_RETENTION`]; every other day uses [`PlanConfig::base_retention`].
    pub fn retention_on(&self, date: Date) -> f64 {
        let days = (self.exam_date - date).whole_days();
        if (0..=EXAM_WINDOW_DAYS).contains(&days) {
            EXAM_RETENTION
        } else {
            self.config.base_retention
        }
    }
}
