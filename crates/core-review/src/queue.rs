use std::collections::{BTreeMap, BTreeSet};

use time::OffsetDateTime;

use crate::CardId;
use crate::scheduler::CardState;

/// New cards a session shows when the caller does not ask for another number, as in the PRD.
pub const DEFAULT_NEW_PER_DAY: usize = 20;

/// Which cards a session may show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueConfig {
    /// How many unseen cards the session introduces.
    pub new_limit: usize,
    /// When set, the session shows only these cards. The app resolves a subject, exam or note
    /// filter to card ids before asking.
    pub filter: Option<BTreeSet<CardId>>,
    /// Cards to show before the rest of their list, such as the cards of an exam's priority notes.
    /// The app resolves note paths to card ids before asking. Within the priority cards and
    /// within the rest, a due card keeps its due order and a new card its id order.
    pub priority: Option<BTreeSet<CardId>>,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self {
            new_limit: DEFAULT_NEW_PER_DAY,
            filter: None,
            priority: None,
        }
    }
}

impl QueueConfig {
    /// The same config with another new-card limit.
    pub fn with_new_limit(mut self, new_limit: usize) -> Self {
        self.new_limit = new_limit;
        self
    }

    /// The same config restricted to `ids`.
    pub fn with_filter(mut self, ids: impl IntoIterator<Item = CardId>) -> Self {
        self.filter = Some(ids.into_iter().collect());
        self
    }

    /// The same config showing `ids` before the rest of their list.
    pub fn with_priority(mut self, ids: impl IntoIterator<Item = CardId>) -> Self {
        self.priority = Some(ids.into_iter().collect());
        self
    }
}

/// Today's session: the cards that are due and a slice of the ones never seen.
///
/// ```
/// use core_review::{DailyQueue, QueueConfig};
/// use std::collections::BTreeMap;
/// use time::macros::datetime;
///
/// let cards = ["A.md#^c-1".to_string(), "B.md#^c-2".to_string()];
/// let queue = DailyQueue::build(
///     &cards,
///     &BTreeMap::new(),
///     datetime!(2025-01-02 00:00 UTC),
///     &QueueConfig::default(),
/// );
/// assert!(queue.due.is_empty());
/// assert_eq!(queue.new, cards);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DailyQueue {
    /// Reviewed cards due before the day ended, most overdue first, then by id. With
    /// [`QueueConfig::priority`] set, the priority cards come first as a group.
    pub due: Vec<CardId>,
    /// Cards with no review, at most [`QueueConfig::new_limit`], by id. With
    /// [`QueueConfig::priority`] set, the priority cards come first as a group.
    pub new: Vec<CardId>,
}

impl DailyQueue {
    /// Build a day's session from every card the vault knows and the states rebuilt from the log.
    ///
    /// `day_end` is the exclusive end of the day, computed by the caller from the user's local
    /// date: the start of tomorrow in the user's timezone, not `now`. A card due at 23:00 belongs
    /// in today's session even if the session opens at 09:00, so the cutoff is the day, not the
    /// instant. A card due before `day_end` is due.
    ///
    /// `cards` is the session's scope; a state for a card outside it is ignored. Duplicate ids and
    /// ids missing from `states` are handled: the former appear once, the latter are new.
    pub fn build(
        cards: &[CardId],
        states: &BTreeMap<CardId, CardState>,
        day_end: OffsetDateTime,
        config: &QueueConfig,
    ) -> Self {
        let mut due = Vec::new();
        let mut new = Vec::new();
        let mut seen = BTreeSet::new();

        for id in cards {
            if !seen.insert(id.as_str()) {
                continue;
            }
            if config
                .filter
                .as_ref()
                .is_some_and(|filter| !filter.contains(id))
            {
                continue;
            }
            match states.get(id) {
                Some(state) if state.due < day_end => due.push((state.due, id.clone())),
                Some(_) => {}
                None => new.push(id.clone()),
            }
        }

        due.sort_by(|left, right| {
            priority_rank(config, &left.1)
                .cmp(&priority_rank(config, &right.1))
                .then_with(|| left.0.cmp(&right.0))
                .then_with(|| left.1.cmp(&right.1))
        });
        new.sort_by(|left, right| {
            priority_rank(config, left)
                .cmp(&priority_rank(config, right))
                .then_with(|| left.cmp(right))
        });
        new.truncate(config.new_limit);

        Self {
            due: due.into_iter().map(|(_, id)| id).collect(),
            new,
        }
    }

    /// How many cards the session shows.
    pub fn len(&self) -> usize {
        self.due.len() + self.new.len()
    }

    /// Whether the session has nothing to show.
    pub fn is_empty(&self) -> bool {
        self.due.is_empty() && self.new.is_empty()
    }
}

/// `0` for a card in the priority set, `1` for the rest, so a plain sort puts priority first.
fn priority_rank(config: &QueueConfig, id: &str) -> u8 {
    match &config.priority {
        Some(priority) if priority.contains(id) => 0,
        _ => 1,
    }
}
