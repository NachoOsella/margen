//! Study Hub and review session helpers for Margen Web.
//!
//! Everything here is built from the store's loaded cards, records, exams and `today`; no
//! function reads the wall clock, so tests and headless scenes pass a fixed date.

use std::collections::{BTreeMap, HashMap};

use core_index::Index;
use core_review::{
    CardId, CardState, DEFAULT_NEW_PER_DAY, DailyQueue, Exam, PlanConfig, Progress, QueueConfig,
    ReviewLog, Scheduler,
};
use core_study::{Card, CardKind};
use core_vault::VaultPath;
use time::{Date, Duration, OffsetDateTime};

use crate::cache::CacheBackend;
use crate::store::WebVaultStore;

/// One deck of the Study Hub: a top-level folder or a `#flashcards/...` tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebDeckSummary {
    /// Stable identifier: `Notes` for a folder, `#flashcards/biology` for a tag deck.
    pub id: String,
    /// The name shown in the hub.
    pub title: String,
    /// Cards due today, most overdue first.
    pub due: usize,
    /// New cards today's session introduces, up to the daily limit.
    pub new_count: usize,
    /// Every card in the deck.
    pub total: usize,
}

/// One exam of the planner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebExamSummary {
    pub name: String,
    pub target_date: Date,
    /// Reviewed share of the exam's cards, 0 to 100.
    pub readiness_pct: u32,
    /// Whole days from today to the exam, never negative.
    pub days_left: i64,
}

/// The Study Hub overview: progress, decks and exams.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebStudyOverview {
    /// Every reviewable card in the vault.
    pub total_cards: usize,
    /// Cards due today across the vault.
    pub due_today: usize,
    /// New cards today's session introduces, up to the daily limit.
    pub new_today: usize,
    /// Cards never reviewed.
    pub new: usize,
    /// Reviewed cards with an interval below 21 days.
    pub learning: usize,
    /// Reviewed cards with an interval of at least 21 days.
    pub mature: usize,
    /// Consecutive review days ending today (or yesterday).
    pub streak: u32,
    /// Reviews recorded today.
    pub reviews_today: usize,
    /// Share of recent reviews that were not Again, when there is one.
    pub retention: Option<f64>,
    /// Decks, in id order.
    pub decks: Vec<WebDeckSummary>,
    /// Exams, by date and name.
    pub exams: Vec<WebExamSummary>,
}

/// One card of a review session, with everything the card view renders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebCardPrompt {
    /// The review log key, such as `Notes/Locks.md#^c-3f9a`.
    pub card_id: String,
    /// The deck the card belongs to.
    pub deck: String,
    /// Vault-relative path of the source note.
    pub source_note: String,
    /// `Q&A`, `Reversed`, `Multiline`, `Cloze` or `Heading`.
    pub kind_label: &'static str,
    /// The Markdown shown before the answer is revealed.
    pub front_md: String,
    /// The Markdown shown as the answer.
    pub back_md: String,
    /// Projected intervals under each rating button, in Again, Hard, Good, Easy order.
    pub interval_previews: [String; 4],
}

/// Today's session: the due prompts and the new ones, already in queue order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionQueue {
    pub due: Vec<WebCardPrompt>,
    pub new: Vec<WebCardPrompt>,
}

impl SessionQueue {
    /// How many cards the session shows.
    pub fn len(&self) -> usize {
        self.due.len() + self.new.len()
    }

    /// Whether the session has nothing to show.
    pub fn is_empty(&self) -> bool {
        self.due.is_empty() && self.new.is_empty()
    }
}

/// The card kind's label, as the rating buttons and the inspector show it.
pub fn kind_label(kind: CardKind) -> &'static str {
    match kind {
        CardKind::Line => "Q&A",
        CardKind::Reversed => "Reversed",
        CardKind::Multiline => "Multiline",
        CardKind::Cloze => "Cloze",
        CardKind::Heading => "Heading",
    }
}

/// The deck a card belongs to: a `#flashcards/<subtag>` nested tag when the note carries one,
/// otherwise its top-level folder.
pub fn deck_of(note: &VaultPath, tags: &[String]) -> String {
    let mut tag_decks: Vec<&str> = tags
        .iter()
        .filter_map(|tag| {
            let tag = tag.trim_start_matches('#');
            tag.starts_with("flashcards/").then_some(tag)
        })
        .collect();
    tag_decks.sort_unstable();
    if let Some(deck) = tag_decks.first() {
        return format!("#{deck}");
    }
    note.as_str()
        .split('/')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// Rebuilds the review log from the store's records, in canonical order.
pub fn review_log(records: &[core_review::Record]) -> ReviewLog {
    let mut log = ReviewLog::new();
    for record in records {
        let _ = log.push(record.clone());
    }
    log
}

/// Replays the review log into one state per reviewed card.
pub fn states(
    records: &[core_review::Record],
    scheduler: &Scheduler,
) -> BTreeMap<CardId, CardState> {
    review_log(records).rebuild(scheduler)
}

/// The parsed review history and the state of every reviewed card, kept in step with the vault.
///
/// Replaying the whole log is what makes each rating cost proportionally to the vault's age, so
/// the store keeps this cache: a review newer than everything already recorded advances one card,
/// and any other change to the records bumps their revision and forces a rebuild here.
#[derive(Debug, Default)]
pub struct StudyHistory {
    /// The records revision this cache reflects, or `None` when it holds nothing yet.
    built: Option<u64>,
    log: ReviewLog,
    states: BTreeMap<CardId, CardState>,
}

impl StudyHistory {
    /// The log and the card states for `records`, rebuilt only when the revision moved.
    pub fn sync(
        &mut self,
        revision: u64,
        records: &[core_review::Record],
        scheduler: &Scheduler,
    ) -> (&ReviewLog, &BTreeMap<CardId, CardState>) {
        if self.built != Some(revision) {
            self.log = review_log(records);
            self.states = self.log.rebuild(scheduler);
            self.built = Some(revision);
        }
        (&self.log, &self.states)
    }

    /// Applies the review the store just recorded, when it is the newest one in the log.
    ///
    /// Anything else (an empty cache, a clock that moved backwards, a log the sync rewrote) leaves
    /// the cache stale, and the next [`sync`](Self::sync) rebuilds it.
    pub fn advance(&mut self, record: &core_review::Record, revision: u64, scheduler: &Scheduler) {
        if self.built.and_then(|built| built.checked_add(1)) != Some(revision) {
            return;
        }
        if self.log.records().last().is_some_and(|last| last > record) {
            self.built = None;
            return;
        }
        let before = self.log.len();
        if self.log.push(record.clone()).is_err() || self.log.len() == before {
            // The line was already in the log: replaying it again would count it twice.
            self.built = None;
            return;
        }
        self.states.insert(
            record.card_id.clone(),
            scheduler.review(self.states.get(&record.card_id), record.rating, record.ts),
        );
        self.built = Some(revision);
    }
}

/// The exclusive end of `today`, in UTC: the start of tomorrow. A card due at 23:00 belongs to
/// today's session.
pub fn day_end(today: Date) -> OffsetDateTime {
    match today.next_day() {
        Some(tomorrow) => tomorrow.midnight().assume_utc(),
        None => today.midnight().assume_utc() + Duration::hours(24),
    }
}

/// Turns every card into its review prompt.
pub fn card_prompts(
    cards: &[Card],
    index: &Index,
    states: &BTreeMap<CardId, CardState>,
    scheduler: &Scheduler,
    now: OffsetDateTime,
) -> Vec<WebCardPrompt> {
    cards
        .iter()
        .filter_map(|card| {
            let card_id = card.key()?;
            let tags = index
                .note(&card.note)
                .map(|note| note.tags.clone())
                .unwrap_or_default();
            Some(WebCardPrompt {
                deck: deck_of(&card.note, &tags),
                source_note: card.note.as_str().to_owned(),
                kind_label: kind_label(card.kind),
                front_md: card.front.clone(),
                back_md: card.back.clone(),
                interval_previews: scheduler
                    .preview_intervals(states.get(&card_id), now)
                    .map(format_interval),
                card_id,
            })
        })
        .collect()
}

/// Builds today's session from every card, honoring `config`'s filters and limits.
pub fn session_queue(
    cards: &[Card],
    index: &Index,
    states: &BTreeMap<CardId, CardState>,
    scheduler: &Scheduler,
    today: Date,
    config: &QueueConfig,
) -> SessionQueue {
    let decks = decks_of(cards, index);
    queue_from(cards, &decks, states, scheduler, day_end(today), config)
}

/// The card ids of every card, in the order [`Card::key`] reports them.
fn card_ids(cards: &[Card]) -> Vec<CardId> {
    cards.iter().filter_map(Card::key).collect()
}

/// A lookup from a card id to the card that reports it.
///
/// The keys borrow `ids`, so building the map costs one hash insert per card and allocates
/// nothing for the keys themselves.
fn cards_by_id<'a>(cards: &'a [Card], ids: &'a [CardId]) -> HashMap<&'a str, &'a Card> {
    cards
        .iter()
        .filter(|card| card.id.is_some())
        .zip(ids)
        .map(|(card, id)| (id.as_str(), card))
        .collect()
}

/// The deck of every note that holds a card, resolved once per snapshot.
///
/// [`deck_of`] reads the note's tags, so resolving it per card copied the same tag list once per
/// card on every study view.
fn decks_of<'a>(cards: &'a [Card], index: &Index) -> BTreeMap<&'a VaultPath, String> {
    let mut decks = BTreeMap::new();
    for card in cards {
        if decks.contains_key(&card.note) {
            continue;
        }
        let tags = index
            .note(&card.note)
            .map(|note| note.tags.as_slice())
            .unwrap_or_default();
        decks.insert(&card.note, deck_of(&card.note, tags));
    }
    decks
}

/// One card of the queue, as the card view renders it.
fn prompt(
    card: &Card,
    card_id: &CardId,
    deck: &str,
    states: &BTreeMap<CardId, CardState>,
    scheduler: &Scheduler,
    now: OffsetDateTime,
) -> WebCardPrompt {
    WebCardPrompt {
        card_id: card_id.clone(),
        deck: deck.to_owned(),
        source_note: card.note.as_str().to_owned(),
        kind_label: kind_label(card.kind),
        front_md: card.front.clone(),
        back_md: card.back.clone(),
        interval_previews: scheduler
            .preview_intervals(states.get(card_id), now)
            .map(format_interval),
    }
}

/// Today's session over `cards`, with the decks already resolved.
fn queue_from(
    cards: &[Card],
    decks: &BTreeMap<&VaultPath, String>,
    states: &BTreeMap<CardId, CardState>,
    scheduler: &Scheduler,
    end: OffsetDateTime,
    config: &QueueConfig,
) -> SessionQueue {
    let ids = card_ids(cards);
    let queue = DailyQueue::build(&ids, states, end, config);
    let by_id = cards_by_id(cards, &ids);
    let pick = |id: &CardId| {
        let card = by_id.get(id.as_str())?;
        let deck = decks.get(&card.note)?;
        Some(prompt(card, id, deck, states, scheduler, end))
    };
    SessionQueue {
        due: queue.due.iter().filter_map(pick).collect(),
        new: queue.new.iter().filter_map(pick).collect(),
    }
}

/// The Study Hub's deck summaries, each with its own due and new counts.
pub fn deck_summaries(
    cards: &[Card],
    index: &Index,
    states: &BTreeMap<CardId, CardState>,
    today: Date,
    new_limit: usize,
) -> Vec<WebDeckSummary> {
    deck_summaries_of(cards, &decks_of(cards, index), states, today, new_limit)
}

/// The deck summaries, with the decks already resolved.
fn deck_summaries_of(
    cards: &[Card],
    decks: &BTreeMap<&VaultPath, String>,
    states: &BTreeMap<CardId, CardState>,
    today: Date,
    new_limit: usize,
) -> Vec<WebDeckSummary> {
    // Card positions per deck, so each deck's ids are built once and the cards stay borrowed.
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (position, card) in cards.iter().enumerate() {
        let Some(deck) = decks.get(&card.note) else {
            continue;
        };
        if card.id.is_none() {
            continue;
        }
        groups.entry(deck.as_str()).or_default().push(position);
    }

    let end = day_end(today);
    let mut summaries = Vec::with_capacity(groups.len());
    for (id, positions) in groups {
        let ids: Vec<CardId> = positions
            .into_iter()
            .filter_map(|position| cards[position].key())
            .collect();
        let queue = DailyQueue::build(
            &ids,
            states,
            end,
            &QueueConfig::default().with_new_limit(new_limit),
        );
        summaries.push(WebDeckSummary {
            title: id.to_owned(),
            id: id.to_owned(),
            due: queue.due.len(),
            new_count: queue.new.len(),
            total: ids.len(),
        });
    }
    summaries
}

/// The planner's exam summaries, with coverage and countdown for each exam.
pub fn exam_summaries(
    exams: &[Exam],
    cards: &[Card],
    index: &Index,
    states: &BTreeMap<CardId, CardState>,
    today: Date,
) -> Vec<WebExamSummary> {
    exams
        .iter()
        .map(|exam| {
            let scope: Vec<CardId> = cards
                .iter()
                .filter_map(|card| {
                    let card_id = card.key()?;
                    let tags = index
                        .note(&card.note)
                        .map(|note| note.tags.as_slice())
                        .unwrap_or_default();
                    exam.subject
                        .contains(card.note.as_str(), tags)
                        .then_some(card_id)
                })
                .collect();
            let plan =
                core_review::ExamPlan::new(&scope, states, today, exam.date, PlanConfig::default());
            let readiness_pct = (plan.reviewed() * 100)
                .checked_div(plan.scope)
                .map_or(100, |pct| pct as u32);
            WebExamSummary {
                name: exam.name.clone(),
                target_date: exam.date,
                readiness_pct,
                days_left: plan.days_left(),
            }
        })
        .collect()
}

/// The Study Hub overview and today's session, as one computation.
///
/// Both views read the same states, decks and progress, so building them together parses the
/// review log once instead of once per view and resolves every note's deck once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StudySnapshot {
    /// The Study Hub's counters, decks and exams.
    pub overview: WebStudyOverview,
    /// Today's due and new prompts.
    pub queue: SessionQueue,
}

/// The complete Study Hub overview and today's session, from the store and the user's date.
pub fn study_snapshot<C: CacheBackend>(store: &WebVaultStore<C>, today: Date) -> StudySnapshot {
    let scheduler = Scheduler::new();
    let mut history = store.study.borrow_mut();
    let (log, states) = history.sync(store.records_revision(), &store.review_records, &scheduler);
    let cards = store.vault_cards.all();
    let decks = decks_of(cards, &store.index);
    let end = day_end(today);
    let queue = queue_from(
        cards,
        &decks,
        states,
        &scheduler,
        end,
        &QueueConfig::default(),
    );
    let ids = card_ids(cards);
    let progress = Progress::build(log, states, &ids, today);
    let overview = WebStudyOverview {
        total_cards: ids.len(),
        due_today: queue.due.len(),
        new_today: queue.new.len(),
        new: progress.new,
        learning: progress.learning,
        mature: progress.mature,
        streak: progress.streak,
        reviews_today: progress.reviews_today,
        retention: progress.retention,
        decks: deck_summaries_of(cards, &decks, states, today, DEFAULT_NEW_PER_DAY),
        exams: exam_summaries(&store.exams, cards, &store.index, states, today),
    };
    StudySnapshot { overview, queue }
}

/// The complete Study Hub overview, from the store and the user's date.
pub fn overview<C: CacheBackend>(store: &WebVaultStore<C>, today: Date) -> WebStudyOverview {
    study_snapshot(store, today).overview
}

/// A whole-day interval as the rating buttons preview it: `1d`, `3d`, `2w`, `3mo`, `1y`.
pub fn format_interval(days: u32) -> String {
    let days = days.max(1);
    if days < 7 {
        return format!("{days}d");
    }
    if days < 30 {
        return format!("{}w", days / 7);
    }
    if days < 365 {
        return format!("{}mo", days / 30);
    }
    format!("{}y", days / 365)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::MemoryCache;
    use crate::store::WebVaultStore;
    use core_review::Rating;
    use std::collections::BTreeSet;

    #[test]
    fn recording_a_review_does_not_skip_unreplayed_remote_reviews() {
        let scheduler = Scheduler::new();
        let mut history = StudyHistory::default();
        history.sync(1, &[], &scheduler);

        let remote = core_review::Record::new(
            "Remote.md#^one",
            OffsetDateTime::UNIX_EPOCH,
            Rating::Good,
            "remote",
            "remote-review",
        )
        .unwrap();
        let local = core_review::Record::new(
            "Local.md#^two",
            OffsetDateTime::UNIX_EPOCH + Duration::days(1),
            Rating::Good,
            "web",
            "local-review",
        )
        .unwrap();
        // The pull advanced the records to revision 2 without refreshing the study view.
        history.advance(&local, 3, &scheduler);
        let (_, states) = history.sync(3, &[remote, local], &scheduler);
        assert_eq!(states.len(), 2);
        assert!(states.contains_key("Remote.md#^one"));
    }

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::from_calendar_date(year, time::Month::try_from(month).unwrap(), day).unwrap()
    }

    fn cards_store() -> WebVaultStore<MemoryCache> {
        let mut store = WebVaultStore::new(MemoryCache::new());
        store.load_demo_fixture(date(2026, 1, 5));
        store
    }

    #[test]
    fn formats_whole_day_intervals() {
        assert_eq!(format_interval(1), "1d");
        assert_eq!(format_interval(6), "6d");
        assert_eq!(format_interval(7), "1w");
        assert_eq!(format_interval(28), "4w");
        assert_eq!(format_interval(30), "1mo");
        assert_eq!(format_interval(365), "1y");
        assert_eq!(format_interval(0), "1d");
    }

    #[test]
    fn decks_follow_folders_and_nested_flashcard_tags() {
        let store = cards_store();
        let today = date(2026, 1, 5);
        let states = BTreeMap::new();
        let decks = deck_summaries(
            store.vault_cards.all(),
            &store.index,
            &states,
            today,
            DEFAULT_NEW_PER_DAY,
        );

        let ids: Vec<&str> = decks.iter().map(|deck| deck.id.as_str()).collect();
        assert!(
            ids.contains(&"Notes"),
            "the Rust note lives in a top-level folder"
        );
        assert!(
            ids.contains(&"#flashcards/biology"),
            "the cells note carries a nested flashcards tag"
        );

        let biology = decks
            .iter()
            .find(|deck| deck.id == "#flashcards/biology")
            .unwrap();
        assert_eq!(biology.total, 2, "two heading cards");
        assert_eq!(biology.due, 0);
        assert_eq!(biology.new_count, 2);

        let notes = decks.iter().find(|deck| deck.id == "Notes").unwrap();
        assert_eq!(
            notes.total, 5,
            "line, two reversed directions, cloze and multiline cards"
        );
    }

    #[test]
    fn overview_counts_reviews_and_schedules_due_cards() {
        let store = cards_store();
        let today = date(2026, 1, 5);
        let summary = overview(&store, today);

        assert_eq!(summary.total_cards, 7);
        // The fixture rated c-1001 Good six days ago: FSRS-5 makes it due again.
        assert!(summary.due_today >= 1);
        assert_eq!(summary.new, 6);
        assert_eq!(summary.reviews_today, 0);
        assert_eq!(summary.streak, 1, "one review yesterday, none today");
        assert_eq!(summary.exams.len(), 2);
        let rust_exam = summary
            .exams
            .iter()
            .find(|exam| exam.name == "Rust basics")
            .unwrap();
        assert_eq!(rust_exam.days_left, 14);
        assert_eq!(
            rust_exam.readiness_pct, 20,
            "one of five Rust cards reviewed"
        );
    }

    #[test]
    fn session_queue_orders_due_and_new_prompts() {
        let store = cards_store();
        let today = date(2026, 1, 5);
        let scheduler = Scheduler::new();
        let states = states(&store.review_records, &scheduler);
        let queue = session_queue(
            store.vault_cards.all(),
            &store.index,
            &states,
            &scheduler,
            today,
            &QueueConfig::default(),
        );

        assert!(!queue.due.is_empty());
        assert!(!queue.new.is_empty());
        let due_prompt = &queue.due[0];
        assert_eq!(due_prompt.card_id, "Notes/Rust.md#^c-1001");
        assert_eq!(due_prompt.deck, "Notes");
        assert_eq!(due_prompt.kind_label, "Q&A");
        assert_eq!(due_prompt.interval_previews.len(), 4);
        assert!(due_prompt.interval_previews[0].ends_with('d'));
        // The reviewed card's interval previews change with its state, unlike a new card's.
        let new_prompt = queue
            .new
            .iter()
            .find(|prompt| prompt.card_id.contains("#^c-1003"))
            .expect("the cloze card is new");
        assert_eq!(new_prompt.kind_label, "Cloze");
    }

    #[test]
    fn quick_reviews_and_filters_stay_in_the_config() {
        let store = cards_store();
        let today = date(2026, 1, 5);
        let states = BTreeMap::new();
        let only_biology: BTreeSet<String> = store
            .vault_cards
            .all()
            .iter()
            .filter(|card| card.note.as_str().contains("Biology"))
            .filter_map(Card::key)
            .collect();
        let queue = session_queue(
            store.vault_cards.all(),
            &store.index,
            &states,
            &Scheduler::new(),
            today,
            &QueueConfig::default().with_filter(only_biology),
        );
        assert_eq!(queue.len(), 2);
        assert!(queue.due.is_empty());
        assert!(
            queue
                .new
                .iter()
                .all(|prompt| prompt.source_note.contains("Biology"))
        );
    }

    #[test]
    fn day_end_is_the_start_of_tomorrow_in_utc() {
        let today = date(2026, 1, 5);
        let end = day_end(today);
        assert_eq!(end.date(), date(2026, 1, 6));
        assert_eq!((end.hour(), end.minute(), end.second()), (0, 0, 0));

        let ratings = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];
        assert_eq!(ratings.len(), 4);
    }
}
