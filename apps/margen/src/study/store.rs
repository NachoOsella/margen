//! Disk and scheduling work for a study session. Nothing here touches Rune, and every function
//! takes the clock as an argument, so it runs the same on a worker thread and in a test.
//!
//! Cards come from `core-study`, the schedule from `core-review`; this module only moves bytes:
//! it reads notes, writes the block ids a card needs, rebuilds states from
//! `.app/study/reviews.jsonl` and appends one record per rating.

use std::collections::{BTreeMap, HashSet};
use std::hash::BuildHasher;
use std::path::Path;

use core_review::{DailyQueue, QueueConfig, REVIEWS_PATH, Rating, Record, ReviewLog, Scheduler};
use core_study::{Card, extract, insert_missing_ids};
use core_vault::{LocalFs, ReplaceOutcome, Storage, VaultError, VaultPath};
use time::OffsetDateTime;

use crate::vault::block_on;

/// The device name every record carries until the app has a device setting.
pub const DEVICE: &str = "desktop";

/// The card text a session shows. It is a snapshot: the note can change while the session runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardView {
    /// The key the review log stores, `Notes/Locks.md#^c-3f9a`.
    pub key: String,
    pub note: String,
    pub front: String,
    pub back: String,
}

impl CardView {
    fn new(card: &Card) -> Option<Self> {
        Some(Self {
            key: card.key()?,
            note: card.note.as_str().to_owned(),
            front: card.front.clone(),
            back: card.back.clone(),
        })
    }
}

/// Which notes a session draws from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Note(String),
    Vault,
}

/// What a load found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    /// The session's cards: due ones, most overdue first, then new ones.
    pub cards: Vec<CardView>,
    pub due: usize,
    pub new: usize,
    /// Reviewed cards that are not due today.
    pub later: usize,
    /// Notes that could not be read or could not take their card ids, with the reason.
    pub skipped: Vec<String>,
}

/// Builds today's queue for `scope`. `now` fixes the day: a card is due when it falls before the
/// next UTC midnight.
pub fn load(
    root: &Path,
    scope: &Scope,
    now: OffsetDateTime,
    config: &QueueConfig,
    write_ids: bool,
) -> Result<Loaded, String> {
    let fs = open(root)?;
    let notes = match scope {
        Scope::Note(path) => vec![path.clone()],
        Scope::Vault => list_notes(&fs)?,
    };
    let mut loaded = Loaded::default();
    let mut cards: BTreeMap<String, CardView> = BTreeMap::new();
    let mut used = HashSet::new();
    for note in notes {
        match note_cards(&fs, &note, &mut used, write_ids) {
            Ok(found) => {
                for card in found {
                    cards.entry(card.key.clone()).or_insert(card);
                }
            }
            Err(error) => loaded.skipped.push(format!("{note}: {error}")),
        }
    }

    let log = read_log(&fs)?;
    let states = log.rebuild(&Scheduler::new());
    let keys: Vec<String> = cards.keys().cloned().collect();
    let queue = DailyQueue::build(&keys, &states, day_end(now), config);
    loaded.due = queue.due.len();
    loaded.new = queue.new.len();
    loaded.later = keys
        .iter()
        .filter(|key| states.contains_key(*key) && !queue.due.contains(key))
        .count();
    loaded.cards = queue
        .due
        .iter()
        .chain(&queue.new)
        .filter_map(|key| cards.remove(key))
        .collect();
    Ok(loaded)
}

/// The start of the next UTC day. The caller owns the local timezone; until the app has one the
/// day ends at UTC midnight.
pub fn day_end(now: OffsetDateTime) -> OffsetDateTime {
    now.date()
        .next_day()
        .unwrap_or(now.date())
        .midnight()
        .assume_utc()
}

/// The cards a note holds now, read fresh from disk. A session calls this after each rating to
/// notice edits made meanwhile.
pub fn refresh_note(root: &Path, note: &str) -> Result<Vec<CardView>, String> {
    let fs = open(root)?;
    let path = VaultPath::new(note).map_err(|error| error.to_string())?;
    let source = block_on(fs.read_to_string(&path)).map_err(|error| error.to_string())?;
    Ok(extract(&source, &path)
        .iter()
        .filter_map(CardView::new)
        .collect())
}

/// Reads one note, writes the block ids its cards lack and returns its cards. The write only
/// lands when the note still holds the bytes that were read; otherwise the note is skipped and
/// the external edit stays untouched.
fn note_cards(
    fs: &LocalFs,
    note: &str,
    used: &mut HashSet<String>,
    write_ids: bool,
) -> Result<Vec<CardView>, String> {
    let path = VaultPath::new(note).map_err(|error| error.to_string())?;
    let bytes = block_on(fs.read(&path)).map_err(|error| error.to_string())?;
    let source = String::from_utf8(bytes.clone()).map_err(|_| "not valid UTF-8".to_owned())?;
    // A note that never mentions the tag cannot hold cards, so most of a vault costs one read.
    if !source.contains("flashcards") {
        return Ok(Vec::new());
    }
    let update = insert_missing_ids(&source, &path, used);
    // Ids are a hash of the note and card, so a count without the write shows the same cards.
    let source = if update.source == source || !write_ids {
        update.source
    } else {
        match block_on(fs.replace_if(&path, &bytes, update.source.as_bytes())) {
            Ok(ReplaceOutcome::Replaced) => update.source,
            Ok(ReplaceOutcome::Changed) => return Err("changed while reading".to_owned()),
            Err(error) => return Err(error.to_string()),
        }
    };
    Ok(extract(&source, &path)
        .iter()
        .filter_map(CardView::new)
        .collect())
}

fn list_notes(fs: &LocalFs) -> Result<Vec<String>, String> {
    let entries = block_on(fs.list()).map_err(|error| error.to_string())?;
    Ok(entries
        .iter()
        .filter(|entry| !entry.is_dir && entry.path.is_markdown())
        .map(|entry| entry.path.as_str().to_owned())
        .collect())
}

fn open(root: &Path) -> Result<LocalFs, String> {
    LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))
}

fn log_path() -> VaultPath {
    VaultPath::new(REVIEWS_PATH).expect("the review log path is valid")
}

/// The log as stored. A missing file is an empty log; an unreadable one is an error so a session
/// never schedules from, or later overwrites, history it could not read.
fn read_log(fs: &LocalFs) -> Result<ReviewLog, String> {
    match block_on(fs.read(&log_path())) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes).map_err(|_| "the review log is not UTF-8")?;
            Ok(ReviewLog::parse(&text).0)
        }
        Err(VaultError::NotFound { .. }) => Ok(ReviewLog::new()),
        Err(error) => Err(format!("review log: {error}")),
    }
}

/// Adds one review to the log. The whole file is parsed and written back by `core-review`, which
/// keeps lines it does not understand. One writer thread calls this, so appends do not race each
/// other.
pub fn append_review(root: &Path, record: Record) -> Result<(), String> {
    let fs = open(root)?;
    let mut log = read_log(&fs)?;
    log.push(record).map_err(|error| error.to_string())?;
    block_on(fs.write_atomic(&log_path(), log.to_jsonl().as_bytes()))
        .map_err(|error| format!("review log: {error}"))
}

/// Builds the record for a rating. The id is random per process (std's hasher keys), so two
/// devices do not reuse one.
pub fn record(
    key: &str,
    rating: Rating,
    now: OffsetDateTime,
    elapsed_ms: u64,
) -> Result<Record, String> {
    let state = std::hash::RandomState::new();
    let high = state.hash_one((key, now.unix_timestamp_nanos(), 0u8));
    let low = state.hash_one((key, now.unix_timestamp_nanos(), 1u8));
    Record::new(key, now, rating, DEVICE, format!("{high:016x}{low:016x}"))
        .map(|record| record.with_elapsed_ms(elapsed_ms))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(std::path::PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("a clock after 1970")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "margen-study-{name}-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("the temp vault");
            Self(dir)
        }

        fn write(&self, relative: &str, contents: &str) {
            let target = self.0.join(relative);
            std::fs::create_dir_all(target.parent().expect("a parent")).expect("parent");
            std::fs::write(target, contents).expect("the file");
        }

        fn read(&self, relative: &str) -> String {
            std::fs::read_to_string(self.0.join(relative)).expect("the file")
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 2026-03-10 09:00 UTC.
    const NOW: OffsetDateTime = match OffsetDateTime::from_unix_timestamp(1_773_133_200) {
        Ok(now) => now,
        Err(_) => panic!("a valid timestamp"),
    };
    const NOTE: &str = "#flashcards\n\nMutex :: A lock\nSemaphore :: A counter\n";

    fn vault() -> Temp {
        let vault = Temp::new("vault");
        vault.write("Locks.md", NOTE);
        vault.write("Plain.md", "No cards here :: but no tag\n");
        vault
    }

    #[test]
    fn the_queue_holds_only_tagged_cards_and_writes_their_ids() {
        let vault = vault();
        let loaded = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        assert_eq!(loaded.new, 2);
        assert_eq!(loaded.due, 0);
        assert_eq!(loaded.cards.len(), 2);
        assert!(loaded.cards[0].key.starts_with("Locks.md#^c-"));
        assert!(
            vault.read("Locks.md").contains(" ^c-"),
            "ids are in the note"
        );
        assert_eq!(vault.read("Plain.md"), "No cards here :: but no tag\n");

        let again = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        assert_eq!(again.cards, loaded.cards, "ids are stable across loads");
    }

    #[test]
    fn a_note_scope_ignores_other_notes_and_a_missing_note_is_skipped() {
        let vault = vault();
        vault.write("Other.md", "#flashcards\n\nA :: B\n");
        let note = Scope::Note("Other.md".to_owned());
        let loaded = load(&vault.0, &note, NOW, &QueueConfig::default(), true).unwrap();
        assert_eq!(loaded.cards.len(), 1);

        let missing = Scope::Note("Gone.md".to_owned());
        let loaded = load(&vault.0, &missing, NOW, &QueueConfig::default(), true).unwrap();
        assert!(loaded.cards.is_empty());
        assert_eq!(loaded.skipped.len(), 1);
    }

    #[test]
    fn ratings_round_trip_through_the_log_and_resume_the_session() {
        let vault = vault();
        let config = QueueConfig::default();
        let first = load(&vault.0, &Scope::Vault, NOW, &config, true).unwrap();
        let rated = first.cards[0].clone();
        append_review(
            &vault.0,
            record(&rated.key, Rating::Good, NOW, 1500).unwrap(),
        )
        .unwrap();

        let log = vault.read(REVIEWS_PATH);
        assert_eq!(log.lines().count(), 1);
        assert!(log.contains(&rated.key) && log.contains("\"rating\":3"));
        assert!(log.contains("\"elapsed_ms\":1500"));

        // Reopening the session the same day shows only the card left.
        let resumed = load(&vault.0, &Scope::Vault, NOW, &config, true).unwrap();
        assert_eq!(resumed.cards.len(), 1);
        assert_ne!(resumed.cards[0].key, rated.key);
        assert_eq!(resumed.later, 1);

        // A second rating keeps the first line byte for byte.
        let second = &resumed.cards[0];
        append_review(
            &vault.0,
            record(&second.key, Rating::Again, NOW, 0).unwrap(),
        )
        .unwrap();
        let log_after = vault.read(REVIEWS_PATH);
        assert_eq!(log_after.lines().count(), 2);
        assert!(log_after.contains(log.trim_end()));
        let done = load(&vault.0, &Scope::Vault, NOW, &config, true).unwrap();
        assert!(done.cards.is_empty(), "nothing is due: all later");
        assert_eq!(done.later, 2);
    }

    #[test]
    fn cards_come_due_on_a_later_day() {
        let vault = vault();
        let config = QueueConfig::default();
        let first = load(&vault.0, &Scope::Vault, NOW, &config, true).unwrap();
        let key = first.cards[0].key.clone();
        append_review(&vault.0, record(&key, Rating::Easy, NOW, 0).unwrap()).unwrap();
        let later = NOW + time::Duration::days(60);
        let loaded = load(&vault.0, &Scope::Vault, later, &config, true).unwrap();
        assert_eq!(loaded.due, 1);
        assert_eq!(loaded.cards[0].key, key, "the overdue card leads the queue");
    }

    #[test]
    fn unknown_log_lines_survive_an_append() {
        let vault = vault();
        vault.write(REVIEWS_PATH, "not json at all\n");
        let first = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        let key = first.cards[0].key.clone();
        append_review(&vault.0, record(&key, Rating::Hard, NOW, 0).unwrap()).unwrap();
        let log = vault.read(REVIEWS_PATH);
        assert!(log.contains("not json at all"));
        assert!(log.contains(&key));
    }

    #[test]
    fn a_changed_note_refreshes_to_its_current_cards() {
        let vault = vault();
        let first = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        let edited = vault
            .read("Locks.md")
            .replace("A lock", "A mutual exclusion lock");
        vault.write("Locks.md", &edited);
        let fresh = refresh_note(&vault.0, "Locks.md").unwrap();
        assert_eq!(fresh.len(), 2);
        assert_eq!(fresh[0].key, first.cards[0].key, "the id keeps the key");
        assert_eq!(fresh[0].back, "A mutual exclusion lock");

        vault.write("Locks.md", "#flashcards\n");
        assert!(refresh_note(&vault.0, "Locks.md").unwrap().is_empty());
        std::fs::remove_file(vault.0.join("Locks.md")).unwrap();
        assert!(refresh_note(&vault.0, "Locks.md").is_err());
    }

    #[test]
    fn an_empty_vault_loads_an_empty_queue() {
        let vault = Temp::new("empty");
        let loaded = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        assert_eq!(loaded, Loaded::default());
    }
}
