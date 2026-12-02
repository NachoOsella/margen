//! Disk and scheduling work for a study session. Nothing here touches Rune, and every function
//! takes the clock as an argument, so it runs the same on a worker thread and in a test.
//!
//! Cards come from `core-study`, the schedule from `core-review`; this module only moves bytes:
//! it reads notes, gives each card an identity, rebuilds states from `.app/study/reviews.jsonl`
//! and appends one record per rating. Notes are only read: a card without a block id in its note
//! gets one recorded in `.app/study/cards.tsv`, so a session never races the editor for a note.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::BuildHasher;
use std::path::Path;

use core_review::{DailyQueue, QueueConfig, REVIEWS_PATH, Rating, Record, ReviewLog, Scheduler};
use core_study::{Card, CardKind, extract};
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
    let sidecar = read_sidecar(&fs)?;
    let mut fresh = Vec::new();
    for note in notes {
        match note_cards(&fs, &note, &sidecar, &mut fresh) {
            Ok(found) => {
                for card in found {
                    cards.entry(card.key.clone()).or_insert(card);
                }
            }
            Err(error) => loaded.skipped.push(format!("{note}: {error}")),
        }
    }

    // Ids are derived from the card text, so a failed write only means they are derived again.
    if write_ids
        && !fresh.is_empty()
        && let Err(error) = save_sidecar(&fs, &fresh)
    {
        loaded.skipped.push(format!("{SIDECAR_PATH}: {error}"));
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
    let sidecar = read_sidecar(&fs)?;
    Ok(identify(&source, &path, &sidecar, &mut Vec::new()))
}

/// Reads one note and returns its cards. The note is never written.
fn note_cards(
    fs: &LocalFs,
    note: &str,
    sidecar: &Sidecar,
    fresh: &mut Vec<Entry>,
) -> Result<Vec<CardView>, String> {
    let path = VaultPath::new(note).map_err(|error| error.to_string())?;
    let bytes = block_on(fs.read(&path)).map_err(|error| error.to_string())?;
    let source = String::from_utf8(bytes).map_err(|_| "not valid UTF-8".to_owned())?;
    // A note that never mentions the tag cannot hold cards, so most of a vault costs one read.
    if !source.contains("flashcards") {
        return Ok(Vec::new());
    }
    Ok(identify(&source, &path, sidecar, fresh))
}

/// A card block the sidecar recorded: what it looked like when its id was last confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    kind: String,
    question: String,
    answer: String,
    position: usize,
    id: String,
}

/// What `.app/study/cards.tsv` holds.
#[derive(Default)]
struct Sidecar {
    /// The recorded blocks of each note. A later line for an id replaces the earlier one.
    blocks: HashMap<String, Vec<Known>>,
    /// Ids an older build recorded as `note, block hash, id`, by note and then by hash. They are
    /// only read: a card that takes one is recorded again in the current format.
    legacy: HashMap<String, HashMap<String, String>>,
}

/// One sidecar line to write: the note and what it recorded.
type Entry = (String, Known);

/// A card block of the note as it reads now.
struct Block {
    line: usize,
    kind: CardKind,
    question: String,
    answer: String,
    /// Whether the card may keep its id after one of its two texts changed. A reversed card has
    /// no single question and a cloze line is one text, so they only match exactly.
    loose: bool,
}

/// The cards of `source` with an id each. An id written in the note is kept as it is. A card
/// without one takes an id from the sidecar, or a new id that is pushed to `fresh` for the caller
/// to record. Cards that share a line share its id.
///
/// The rule that decides which id a block takes (see docs/study.md): first an exact match on
/// question and answer, at the same position before anywhere else; then an id an older build
/// recorded for a question no other card shares; then, among the blocks left, the block at the
/// same position of the same kind whose question or answer is unchanged; everything else is a new
/// card. A recorded id goes to at most one block, a block takes at most one id, and any ambiguity
/// leaves the history unassigned, so an id never moves to a different card.
fn identify(
    source: &str,
    note: &VaultPath,
    sidecar: &Sidecar,
    fresh: &mut Vec<Entry>,
) -> Vec<CardView> {
    let lines: Vec<&str> = source.lines().collect();
    let cards = extract(source, note);
    let mut blocks: Vec<Block> = Vec::new();
    for card in cards.iter().filter(|card| card.id.is_none()) {
        if blocks.iter().any(|block| block.line == card.lines.start) {
            continue;
        }
        blocks.push(block_of(card, &lines));
    }

    let known = sidecar
        .blocks
        .get(note.as_str())
        .map_or(&[][..], Vec::as_slice);
    let legacy = sidecar.legacy.get(note.as_str());
    let mut taken: HashSet<String> = known.iter().map(|known| known.id.clone()).collect();
    taken.extend(
        legacy
            .into_iter()
            .flat_map(|legacy| legacy.values().cloned()),
    );
    let mut owner: Vec<Option<usize>> = vec![None; known.len()];
    let mut ids: Vec<Option<String>> = vec![None; blocks.len()];

    // Unchanged cards. Identical cards first take the record at their own place, so when one of
    // them is edited later the unchanged one does not take the edited one's id.
    for same_place in [true, false] {
        for (at, block) in blocks.iter().enumerate() {
            if ids[at].is_some() {
                continue;
            }
            let hit = known.iter().enumerate().find(|(slot, known)| {
                owner[*slot].is_none()
                    && (!same_place || known.position == at)
                    && kind_of(&known.kind) == Some(block.kind)
                    && known.question == block.question
                    && known.answer == block.answer
            });
            if let Some((slot, known)) = hit {
                owner[slot] = Some(at);
                ids[at] = Some(known.id.clone());
            }
        }
    }

    // Ids from the older sidecar format, which keyed a block by its question and how many blocks
    // with the same question came before it. Only a question that was and still is unique in the
    // note migrates: duplicates never inherit by order. An id the current format already records
    // belongs to that record.
    if let Some(legacy) = legacy {
        for at in 0..blocks.len() {
            let block = &blocks[at];
            if ids[at].is_some()
                || blocks
                    .iter()
                    .filter(|other| other.question == block.question)
                    .count()
                    != 1
            {
                continue;
            }
            let hash =
                |occurrence| legacy_hash(note.as_str(), block.kind, &block.question, occurrence);
            let (Some(id), None) = (legacy.get(&hash(0)), legacy.get(&hash(1))) else {
                continue;
            };
            let recorded = known.iter().any(|known| known.id == *id);
            if !recorded && !ids.iter().flatten().any(|other| other == id) {
                ids[at] = Some(id.clone());
            }
        }
    }

    // Partial matches look at the whole note before anything is assigned. A card may take the id
    // of a recorded block that kept its place and one of its two texts, but only when that is the
    // one unmatched card that shares either text with the record, and no other record claims the
    // card. Any other overlap is ambiguous: the history stays unassigned and the cards get new ids.
    let unmatched: Vec<usize> = (0..blocks.len()).filter(|at| ids[*at].is_none()).collect();
    let mut claims: Vec<Vec<usize>> = vec![Vec::new(); blocks.len()];
    for (slot, known) in known.iter().enumerate() {
        if owner[slot].is_some() || ids.iter().flatten().any(|id| *id == known.id) {
            continue;
        }
        let Some(kind) = kind_of(&known.kind) else {
            continue;
        };
        let sharing: Vec<usize> = unmatched
            .iter()
            .copied()
            .filter(|at| {
                let block = &blocks[*at];
                block.kind == kind
                    && (known.question == block.question || known.answer == block.answer)
            })
            .collect();
        if let [at] = sharing[..]
            && blocks[at].loose
            && known.position == at
        {
            claims[at].push(slot);
        }
    }
    for (at, slots) in claims.iter().enumerate() {
        if let [slot] = slots[..] {
            owner[slot] = Some(at);
            ids[at] = Some(known[slot].id.clone());
        }
    }
    for (at, block) in blocks.iter().enumerate() {
        let id = match ids[at].clone() {
            Some(id) => id,
            None => {
                let seed = block_hash(note.as_str(), block, at);
                let id = new_id(&seed, &taken);
                taken.insert(id.clone());
                id
            }
        };
        let entry = Known {
            kind: kind_name(block.kind).to_owned(),
            question: block.question.clone(),
            answer: block.answer.clone(),
            position: at,
            id: id.clone(),
        };
        if !known.contains(&entry) {
            fresh.push((note.as_str().to_owned(), entry));
        }
        ids[at] = Some(id);
    }

    let mut views = Vec::new();
    for mut card in cards {
        if card.id.is_none() {
            let at = blocks
                .iter()
                .position(|block| block.line == card.lines.start);
            card.id = at.and_then(|at| ids[at].clone());
        }
        views.extend(CardView::new(&card));
    }
    views
}

/// The kind a recorded name stands for. An unknown name, from a newer build, matches no kind.
fn kind_of(name: &str) -> Option<CardKind> {
    [
        CardKind::Line,
        CardKind::Reversed,
        CardKind::Multiline,
        CardKind::Cloze,
        CardKind::Heading,
    ]
    .into_iter()
    .find(|kind| kind_name(*kind) == name)
}

fn kind_name(kind: CardKind) -> &'static str {
    match kind {
        CardKind::Line => "line",
        CardKind::Reversed => "reversed",
        CardKind::Multiline => "multiline",
        CardKind::Cloze => "cloze",
        CardKind::Heading => "heading",
    }
}

fn block_of(card: &Card, lines: &[&str]) -> Block {
    let line = card.lines.start;
    match card.kind {
        CardKind::Reversed => {
            let (low, high) = if card.front <= card.back {
                (&card.front, &card.back)
            } else {
                (&card.back, &card.front)
            };
            Block {
                line,
                kind: card.kind,
                question: format!("{low}\u{1f}{high}"),
                answer: String::new(),
                loose: false,
            }
        }
        CardKind::Cloze => Block {
            line,
            kind: card.kind,
            question: lines
                .get(line)
                .map_or_else(String::new, |text| (*text).to_owned()),
            answer: String::new(),
            loose: false,
        },
        _ => Block {
            line,
            kind: card.kind,
            question: card.front.clone(),
            answer: card.back.clone(),
            loose: true,
        },
    }
}

/// FNV-1a over the note, the block's texts and its position, in hex. Stable across platforms and
/// releases. It only seeds a new id; the id is then recorded, so editing the card does not change it.
fn block_hash(note: &str, block: &Block, position: usize) -> String {
    fnv(&[
        note,
        kind_name(block.kind),
        &block.question,
        &block.answer,
        &position.to_string(),
    ])
}

/// The block hash of the older sidecar format: the note, the kind as `Debug` spells it, the
/// question and how many blocks with the same question came before it.
fn legacy_hash(note: &str, kind: CardKind, question: &str, occurrence: usize) -> String {
    fnv(&[
        note,
        &format!("{kind:?}"),
        question,
        &occurrence.to_string(),
    ])
}

fn fnv(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.bytes().chain(std::iter::once(0x1f)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

/// An id for a block hash that no other card of the note uses. The `s-` prefix keeps it apart from
/// the `c-` ids written in notes.
fn new_id(hash: &str, taken: &HashSet<String>) -> String {
    for length in [8, 12, 16] {
        let id = format!("s-{}", &hash[..length]);
        if !taken.contains(&id) {
            return id;
        }
    }
    (0u32..)
        .map(|salt| format!("s-{hash}{salt}"))
        .find(|id| !taken.contains(id))
        .expect("an unused id exists")
}

const SIDECAR_PATH: &str = ".app/study/cards.tsv";

fn sidecar_path() -> VaultPath {
    VaultPath::new(SIDECAR_PATH).expect("the sidecar path is valid")
}

/// The recorded blocks. A missing file is empty and a malformed line is ignored: a damaged
/// sidecar costs the lookup, and the cards get new ids. Fields are tab separated, with the texts
/// escaped: note, kind, position, id, question, answer. A line of three fields comes from the
/// older format, note, block hash and id, and is kept for migration.
fn read_sidecar(fs: &LocalFs) -> Result<Sidecar, String> {
    let bytes = match block_on(fs.read(&sidecar_path())) {
        Ok(bytes) => bytes,
        Err(VaultError::NotFound { .. }) => return Ok(Sidecar::default()),
        Err(error) => return Err(format!("{SIDECAR_PATH}: {error}")),
    };
    let mut sidecar = Sidecar::default();
    for line in String::from_utf8_lossy(&bytes).lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if let [note, hash, id] = fields[..] {
            if !id.is_empty() {
                sidecar
                    .legacy
                    .entry(note.to_owned())
                    .or_default()
                    .entry(hash.to_owned())
                    .or_insert_with(|| id.to_owned());
            }
            continue;
        }
        let [note, kind, position, id, question, answer] = fields[..] else {
            continue;
        };
        let Ok(position) = position.parse() else {
            continue;
        };
        let entry = Known {
            kind: kind.to_owned(),
            question: unescape(question),
            answer: unescape(answer),
            position,
            id: id.to_owned(),
        };
        let blocks = sidecar.blocks.entry(note.to_owned()).or_default();
        blocks.retain(|known| known.id != entry.id);
        blocks.push(entry);
    }
    Ok(sidecar)
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Appends the entries the file lacks. Paths that hold a tab or a line break cannot be written in
/// a line and are left to be derived again.
fn save_sidecar(fs: &LocalFs, entries: &[Entry]) -> Result<(), String> {
    let lines: Vec<String> = entries
        .iter()
        .filter(|(note, _)| !note.contains(['\t', '\n', '\r']))
        .map(|(note, known)| {
            format!(
                "{note}\t{}\t{}\t{}\t{}\t{}",
                known.kind,
                known.position,
                known.id,
                escape(&known.question),
                escape(&known.answer)
            )
        })
        .collect();
    update(fs, &sidecar_path(), |current| append_lines(current, &lines))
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

/// Adds one review to the log by appending its line to the bytes on disk. Existing lines are never
/// parsed, dropped or reordered, so a line this version does not understand survives and a second
/// app on the same vault loses nothing: the write only lands on the bytes that were read, and
/// otherwise the log is read again and the line appended to what the other writer left.
pub fn append_review(root: &Path, record: Record) -> Result<(), String> {
    let fs = open(root)?;
    let line = record.to_jsonl().map_err(|error| error.to_string())?;
    update(&fs, &log_path(), |current| {
        append_lines(current, &[line.trim_end().to_owned()])
    })
    .map_err(|error| format!("review log: {error}"))
}

/// `current` plus the lines it does not hold yet, or `None` when it holds them all.
fn append_lines(current: &[u8], lines: &[String]) -> Option<Vec<u8>> {
    let held: HashSet<&[u8]> = current.split(|byte| *byte == b'\n').collect();
    let mut next = current.to_vec();
    let mut changed = false;
    for line in lines.iter().filter(|line| !held.contains(line.as_bytes())) {
        if !next.is_empty() && !next.ends_with(b"\n") {
            next.push(b'\n');
        }
        next.extend_from_slice(line.as_bytes());
        next.push(b'\n');
        changed = true;
    }
    changed.then_some(next)
}

/// Attempts at one update before giving up. Another writer has to land between every read and
/// write to use them all.
const UPDATE_ATTEMPTS: usize = 8;

/// Replaces a file with what `edit` makes of its current bytes (empty when it does not exist).
/// `edit` returns `None` when nothing needs writing. The write only lands on the bytes `edit`
/// saw; when another writer got in first the file is read again and `edit` runs again.
fn update(
    fs: &LocalFs,
    path: &VaultPath,
    mut edit: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> Result<(), String> {
    let mut seen = false;
    for _ in 0..UPDATE_ATTEMPTS {
        match block_on(fs.read(path)) {
            Ok(current) => {
                seen = true;
                let Some(next) = edit(&current) else {
                    return Ok(());
                };
                match block_on(fs.replace_if(path, &current, &next)) {
                    Ok(ReplaceOutcome::Replaced) => return Ok(()),
                    Ok(ReplaceOutcome::Changed) => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            // A file that was there a moment ago is being replaced by another writer: wait for it
            // instead of creating a second file that the other writer then cannot restore over.
            Err(VaultError::NotFound { .. }) if seen => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(VaultError::NotFound { .. }) => {
                let Some(next) = edit(&[]) else {
                    return Ok(());
                };
                match block_on(fs.create_new(path, &next)) {
                    Ok(()) => return Ok(()),
                    Err(VaultError::AlreadyExists { .. }) => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("it kept changing while it was written".to_owned())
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
        assert!(loaded.cards[0].key.starts_with("Locks.md#^s-"));
        assert_eq!(vault.read("Locks.md"), NOTE, "notes are never written");
        assert_eq!(vault.read(SIDECAR_PATH).lines().count(), 2);
        assert_eq!(vault.read("Plain.md"), "No cards here :: but no tag\n");

        let again = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        assert_eq!(again.cards, loaded.cards, "ids are stable across loads");
    }

    #[test]
    fn ids_written_in_a_note_are_kept_and_edits_keep_the_sidecar_id() {
        let vault = Temp::new("ids");
        vault.write("Own.md", "#flashcards\n\nA :: B ^c-1234\n");
        vault.write("Locks.md", NOTE);
        let config = QueueConfig::default();
        let first = load(&vault.0, &Scope::Vault, NOW, &config, true).unwrap();
        assert!(first.cards.iter().any(|card| card.key == "Own.md#^c-1234"));
        assert_eq!(vault.read(SIDECAR_PATH).lines().count(), 2, "only Locks.md");

        // An edited answer keeps the card and its id.
        vault.write("Locks.md", &NOTE.replace("A lock", "A mutual lock"));
        let edited = load(&vault.0, &Scope::Vault, NOW, &config, true).unwrap();
        assert_eq!(edited.cards, {
            let mut expected = first.cards.clone();
            for card in &mut expected {
                if card.back == "A lock" {
                    card.back = "A mutual lock".to_owned();
                }
            }
            expected
        });
    }

    fn keys(vault: &Temp, config: &QueueConfig) -> Vec<(String, String)> {
        let loaded = load(&vault.0, &Scope::Vault, NOW, config, true).unwrap();
        loaded
            .cards
            .into_iter()
            .map(|card| (card.front, card.key))
            .collect()
    }

    #[test]
    fn a_duplicate_question_never_passes_its_id_to_the_other_card() {
        let vault = Temp::new("dup");
        let config = QueueConfig::default();
        vault.write("D.md", "#flashcards\n\nQ :: First\nQ :: Second\n");
        let by_answer = |vault: &Temp| {
            let loaded = load(&vault.0, &Scope::Vault, NOW, &config, true).unwrap();
            loaded
                .cards
                .into_iter()
                .map(|card| (card.back, card.key))
                .collect::<std::collections::HashMap<_, _>>()
        };
        let old = by_answer(&vault);
        assert_ne!(old["First"], old["Second"]);

        // Editing the first question must not hand its id to the second card.
        vault.write("D.md", "#flashcards\n\nQ edited :: First\nQ :: Second\n");
        let new = by_answer(&vault);
        assert_eq!(
            new["First"], old["First"],
            "same answer and place: history kept"
        );
        assert_eq!(
            new["Second"], old["Second"],
            "the second card keeps its own id"
        );

        // Swapping the order moves each card with its text, not with its place.
        vault.write("D.md", "#flashcards\n\nQ :: Second\nQ edited :: First\n");
        let swapped = by_answer(&vault);
        assert_eq!(swapped["First"], old["First"]);
        assert_eq!(swapped["Second"], old["Second"]);

        // A card whose question and answer both change is a new card.
        vault.write("D.md", "#flashcards\n\nQ :: Second\nOther :: Else\n");
        let reset = by_answer(&vault);
        assert_eq!(reset["Second"], old["Second"]);
        assert!(!old.values().any(|key| *key == reset["Else"]));
    }

    #[test]
    fn an_ambiguous_partial_match_never_moves_an_id_to_another_card() {
        let vault = Temp::new("ambiguous");
        let config = QueueConfig::default();
        vault.write("A.md", "#flashcards\n\nQ :: A\n");
        let by_question = |vault: &Temp| {
            let loaded = load(&vault.0, &Scope::Vault, NOW, &config, true).unwrap();
            loaded
                .cards
                .into_iter()
                .map(|card| (card.front, card.key))
                .collect::<std::collections::HashMap<_, _>>()
        };
        let original = by_question(&vault)["Q"].clone();

        // A card is inserted above, then the original is edited before the next scan: `New`
        // shares the answer and the position with the old record, so the match is ambiguous.
        vault.write("A.md", "#flashcards\n\nNew :: A\nQ :: B\n");
        let after = by_question(&vault);
        assert_ne!(
            after["New"], original,
            "the id did not move to the new card"
        );
        assert_ne!(after["Q"], original, "and the history stays unassigned");
        assert_ne!(after["New"], after["Q"]);
    }

    #[test]
    fn rewording_a_question_keeps_the_card_when_answer_and_place_stay() {
        let vault = Temp::new("reword");
        let config = QueueConfig::default();
        vault.write(
            "R.md",
            "#flashcards\n\nWhat is a mutex? :: A lock\nB :: C\n",
        );
        let before = keys(&vault, &config);
        vault.write("R.md", "#flashcards\n\nDefine a mutex :: A lock\nB :: C\n");
        let after = keys(&vault, &config);
        let id = |list: &[(String, String)], front: &str| {
            list.iter().find(|(f, _)| f == front).unwrap().1.clone()
        };
        assert_eq!(
            id(&before, "What is a mutex?"),
            id(&after, "Define a mutex")
        );
        assert_eq!(id(&before, "B"), id(&after, "B"));
    }

    fn by_answer(vault: &Temp) -> HashMap<String, String> {
        let loaded = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        loaded
            .cards
            .into_iter()
            .map(|card| (card.back, card.key))
            .collect()
    }

    #[test]
    fn identical_cards_that_diverge_keep_their_own_ids() {
        for (edited, changed) in [
            ("#flashcards\n\nQ :: B\nQ :: A\n", 0),
            ("#flashcards\n\nQ :: A\nQ :: B\n", 1),
        ] {
            let vault = Temp::new("identical");
            vault.write("I.md", "#flashcards\n\nQ :: A\nQ :: A\n");
            load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
            let before = refresh_note(&vault.0, "I.md").unwrap();
            assert_ne!(
                before[0].key, before[1].key,
                "identical cards get one id each"
            );

            // Editing one copy: the untouched copy keeps the id of its own place and the edited
            // one keeps its id through the partial match.
            vault.write("I.md", edited);
            let after = by_answer(&vault);
            assert_eq!(after["B"], before[changed].key);
            assert_eq!(after["A"], before[1 - changed].key);
        }
    }

    #[test]
    fn a_card_two_records_claim_takes_neither_id() {
        let vault = Temp::new("claims");
        // Two cards held the first place over time, so the sidecar records both there.
        vault.write("C.md", "#flashcards\n\nQ :: A\n");
        let first = by_answer(&vault)["A"].clone();
        vault.write("C.md", "#flashcards\n\nR :: B\n");
        let second = by_answer(&vault)["B"].clone();
        assert_ne!(first, second);

        // The card now shares the question of one and the answer of the other: either could be
        // its history, so it takes neither.
        vault.write("C.md", "#flashcards\n\nQ :: B\n");
        let after = by_answer(&vault)["B"].clone();
        assert_ne!(after, first);
        assert_ne!(after, second);
    }

    #[test]
    fn reordered_cards_keep_their_ids() {
        let vault = Temp::new("reorder");
        vault.write("O.md", "#flashcards\n\nA :: 1\nB :: 2\nC :: 3\n");
        let old = by_answer(&vault);
        vault.write("O.md", "#flashcards\n\nC :: 3\nA :: 1\nB :: 2\n");
        assert_eq!(by_answer(&vault), old);
    }

    #[test]
    fn ids_from_the_older_sidecar_format_migrate_without_touching_notes() {
        let vault = Temp::new("legacy");
        let note = "#flashcards\n\nMutex :: A lock\nDup :: One\nDup :: Two\n";
        vault.write("L.md", note);
        let hash =
            |kind, question: &str, occurrence| legacy_hash("L.md", kind, question, occurrence);
        let old = [
            format!("L.md\t{}\ts-11111111", hash(CardKind::Line, "Mutex", 0)),
            format!("L.md\t{}\ts-22222222", hash(CardKind::Line, "Dup", 0)),
            format!("L.md\t{}\ts-33333333", hash(CardKind::Line, "Dup", 1)),
        ];
        vault.write(SIDECAR_PATH, &format!("{}\n", old.join("\n")));
        // History the older build wrote under that id.
        let key = "L.md#^s-11111111";
        append_review(&vault.0, record(key, Rating::Good, NOW, 0).unwrap()).unwrap();

        let loaded = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        assert_eq!(loaded.later, 1, "the migrated card keeps its schedule");
        let cards: HashMap<String, String> = refresh_note(&vault.0, "L.md")
            .unwrap()
            .into_iter()
            .map(|card| (card.back, card.key))
            .collect();
        assert_eq!(cards["A lock"], key);
        // Duplicate questions never inherit by order.
        assert!(!cards["One"].ends_with("s-22222222") && !cards["One"].ends_with("s-33333333"));
        assert!(!cards["Two"].ends_with("s-22222222") && !cards["Two"].ends_with("s-33333333"));
        assert_eq!(vault.read("L.md"), note, "notes are never written");
        let sidecar = vault.read(SIDECAR_PATH);
        assert!(sidecar.starts_with(&old.join("\n")), "old lines stay");
        assert!(sidecar.contains("L.md\tline\t0\ts-11111111\tMutex\tA lock"));

        // Once recorded in the current format, an edited answer keeps the id as usual.
        vault.write("L.md", &note.replace("A lock", "A mutual lock"));
        let edited = refresh_note(&vault.0, "L.md").unwrap();
        assert!(
            edited
                .iter()
                .any(|card| card.key == key && card.back == "A mutual lock")
        );
    }

    #[test]
    fn a_damaged_sidecar_line_is_skipped() {
        let vault = vault();
        vault.write(
            SIDECAR_PATH,
            "garbage\nLocks.md\tline\tx\ts-1\tMutex\tA lock\n",
        );
        let loaded = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        assert_eq!(loaded.cards.len(), 2);
        assert!(loaded.cards.iter().all(|card| !card.key.ends_with("#^s-1")));
    }

    #[test]
    fn two_interleaved_writers_keep_every_review() {
        let vault = vault();
        let first = load(&vault.0, &Scope::Vault, NOW, &QueueConfig::default(), true).unwrap();
        let fs = open(&vault.0).unwrap();
        let log = log_path();
        let ours = record(&first.cards[0].key, Rating::Good, NOW, 0).unwrap();
        let theirs = record(&first.cards[1].key, Rating::Again, NOW, 0).unwrap();
        let theirs_line = theirs.to_jsonl().unwrap();

        // The other app lands between our read and our write: the first attempt sees `Changed`,
        // the retry reads their line and appends after it.
        let mut interleaved = false;
        let our_line = ours.to_jsonl().unwrap();
        update(&fs, &log, |current| {
            if !interleaved {
                interleaved = true;
                let written = append_lines(&[], &[theirs_line.trim_end().to_owned()]).unwrap();
                std::fs::create_dir_all(vault.0.join(".app/study")).unwrap();
                std::fs::write(vault.0.join(REVIEWS_PATH), written).unwrap();
            }
            append_lines(current, &[our_line.trim_end().to_owned()])
        })
        .unwrap();

        let text = vault.read(REVIEWS_PATH);
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains(theirs_line.trim_end()) && text.contains(our_line.trim_end()));
        assert!(
            text.starts_with(theirs_line.trim_end()),
            "the existing line stays first"
        );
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
        let mutex = fresh.iter().find(|card| card.front == "Mutex").unwrap();
        let before = first
            .cards
            .iter()
            .find(|card| card.front == "Mutex")
            .unwrap();
        assert_eq!(mutex.key, before.key, "the id keeps the key");
        assert_eq!(mutex.back, "A mutual exclusion lock");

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
