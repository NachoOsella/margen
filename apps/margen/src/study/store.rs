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

use core_config::Study;
use core_markdown::PropertyValue;
use core_review::{
    ActivityDay, CardState, DailyQueue, EXAM_WINDOW_DAYS, EXAMS_PATH, Exam, ExamPlan,
    FORECAST_DAYS, ForecastDay, PlanConfig, Progress, QueueConfig, RETENTION_DAYS, REVIEWS_PATH,
    Rating, Record, RetentionWindow, ReviewLog, Scheduler, Subject, SubjectRetention,
};
use core_study::{Card, CardKind, extract};
use core_vault::{LocalFs, ReplaceOutcome, Storage, VaultError, VaultPath};
use time::OffsetDateTime;

use crate::vault::block_on;

/// The device name every record carries until the app has a device setting.
pub const DEVICE: &str = "desktop";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardMaturity {
    New,
    Learning,
    Mature,
}

impl CardMaturity {
    fn from_state(state: Option<&CardState>) -> Self {
        match state {
            None => Self::New,
            Some(state) if state.interval_days() >= core_review::MATURE_DAYS => Self::Mature,
            Some(_) => Self::Learning,
        }
    }
}

/// The card text a session shows. It is a snapshot: the note can change while the session runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardView {
    /// The key the review log stores, `Notes/Locks.md#^c-3f9a`.
    pub key: String,
    pub note: String,
    pub front: String,
    pub back: String,
    pub kind: CardKind,
    pub maturity: CardMaturity,
    pub intervals: Option<[u32; 4]>,
    /// Zero-based line where the card starts in its note, to open the note there.
    pub line: usize,
}

impl CardView {
    fn new(card: &Card) -> Option<Self> {
        Some(Self {
            key: card.key()?,
            note: card.note.as_str().to_owned(),
            front: card.front.clone(),
            back: card.back.clone(),
            kind: card.kind,
            maturity: CardMaturity::New,
            intervals: None,
            line: card.lines.start,
        })
    }
}

pub struct NoteCardPreview {
    pub kind: CardKind,
    pub front: String,
    #[allow(
        dead_code,
        reason = "The inspector shows the front without revealing the answer."
    )]
    pub back: String,
    pub line: usize,
}

/// Extracts cards from an in-memory note without assigning ids or opening the vault.
pub fn extract_note_preview(source: &str, note: &str) -> Vec<NoteCardPreview> {
    if !source.contains("flashcards") {
        return Vec::new();
    }
    let Ok(path) = VaultPath::new(note) else {
        return Vec::new();
    };
    extract(source, &path)
        .into_iter()
        .map(|card| NoteCardPreview {
            kind: card.kind,
            front: card.front,
            back: card.back,
            line: card.lines.start,
        })
        .collect()
}

/// Which notes a session draws from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Note(String),
    Vault,
    /// Notes in some folders, with some tags, or named.
    Subject(Subject),
    /// The subject of an exam. A review session follows the exam's plan: its daily new-card
    /// target and, in the final week, its higher retention.
    Exam(Exam),
}

impl Scope {
    fn subject(&self) -> Option<&Subject> {
        match self {
            Scope::Subject(subject) => Some(subject),
            Scope::Exam(exam) => Some(&exam.subject),
            Scope::Note(_) | Scope::Vault => None,
        }
    }
}

/// What a session does with a rating.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Today's due and new cards. Each rating is appended to the review log and moves the card's
    /// schedule.
    Review,
    /// Every card in scope, in note order. Ratings are counted and never written.
    Quick,
    /// A timed test over a sample of the cards in scope, with results by note. Ratings are
    /// counted and never written.
    Mock,
}

/// Most cards a mock exam asks.
pub const MOCK_CARDS: usize = 30;

/// Days the progress view's activity heatmap covers: twelve whole weeks.
pub const HEATMAP_DAYS: usize = 84;

/// Seconds a mock exam allows per card.
pub const MOCK_SECONDS_PER_CARD: f64 = 60.0;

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

/// Builds the session for `scope`. In [`Mode::Review`] that is today's queue, where `now` fixes the
/// day: a card is due when it falls before the next UTC midnight. The other modes take every card
/// in scope and never look at the schedule, though the counts still describe it.
///
/// The session schedules with the default FSRS retention and the caller's new-card limit.
/// [`load_with_config`] is the same session driven by the vault's study settings.
#[cfg(test)]
pub fn load(
    root: &Path,
    scope: &Scope,
    mode: Mode,
    now: OffsetDateTime,
    config: &QueueConfig,
    write_ids: bool,
) -> Result<Loaded, String> {
    load_session(root, scope, mode, now, config, write_ids, &Study::default())
}

/// The same session with the vault's study settings: [`Study::new_cards_per_day`] replaces the
/// queue's new-card limit, [`Study::desired_retention`] sets the schedule and an exam's base
/// retention, and [`Study::exam_retention`] raises it in the final week before the exam. `config`
/// still carries the caller's filter.
pub fn load_with_config(
    root: &Path,
    scope: &Scope,
    mode: Mode,
    now: OffsetDateTime,
    config: &QueueConfig,
    write_ids: bool,
    study: &Study,
) -> Result<Loaded, String> {
    let config = config.clone().with_new_limit(study.new_cards_per_day);
    load_session(root, scope, mode, now, &config, write_ids, study)
}

fn load_session(
    root: &Path,
    scope: &Scope,
    mode: Mode,
    now: OffsetDateTime,
    config: &QueueConfig,
    write_ids: bool,
    study: &Study,
) -> Result<Loaded, String> {
    let fs = open(root)?;
    let notes = match scope {
        Scope::Note(path) => vec![path.clone()],
        _ => list_notes(&fs)?,
    };
    let mut loaded = Loaded::default();
    let sidecar = read_sidecar(&fs)?;
    let mut fresh = Vec::new();
    let mut ordered: Vec<CardView> = Vec::new();
    for note in notes {
        match note_cards(&fs, &note, &sidecar, &mut fresh) {
            Ok((found, tags)) => {
                if scope
                    .subject()
                    .is_none_or(|subject| subject.contains(&note, &tags))
                {
                    ordered.extend(found);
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
    let scheduler = Scheduler::new().with_desired_retention(session_retention(study, scope, now));
    let states = log.rebuild(&scheduler);
    for card in &mut ordered {
        card.maturity = CardMaturity::from_state(states.get(&card.key));
    }
    let mut cards: BTreeMap<String, CardView> = BTreeMap::new();
    for card in &ordered {
        cards
            .entry(card.key.clone())
            .or_insert_with(|| card.clone());
    }
    let keys: Vec<String> = cards.keys().cloned().collect();
    let mut config = config.clone();
    if let Scope::Exam(exam) = scope {
        let plan = ExamPlan::new(&keys, &states, now.date(), exam.date, plan_config(study));
        // The plan's pace is a floor: a far exam still allows the usual new cards, and a near
        // one raises the limit to what the deadline needs.
        config.new_limit = config.new_limit.max(plan.new_cards_per_day());
        // An exam's priority notes come first in both lists of the queue. The notes are paths,
        // so the filter runs over the card's source note, not its key.
        let priority: Vec<String> = cards
            .values()
            .filter(|card| exam.prioritizes(&card.note))
            .map(|card| card.key.clone())
            .collect();
        if !priority.is_empty() {
            config = config.with_priority(priority);
        }
    }
    let queue = DailyQueue::build(&keys, &states, day_end(now), &config);
    loaded.due = queue.due.len();
    loaded.new = queue.new.len();
    loaded.later = keys
        .iter()
        .filter(|key| states.contains_key(*key) && !queue.due.contains(key))
        .count();
    loaded.cards = match mode {
        Mode::Review => queue
            .due
            .iter()
            .chain(&queue.new)
            .filter_map(|key| {
                let mut card = cards.remove(key)?;
                card.intervals = Some(scheduler.preview_intervals(states.get(key), now));
                Some(card)
            })
            .collect(),
        Mode::Quick => {
            let mut seen = HashSet::new();
            ordered.retain(|card| seen.insert(card.key.clone()));
            ordered
        }
        Mode::Mock => mock_sample(cards.into_values().collect(), now),
    };
    Ok(loaded)
}

/// The retention a session schedules with: the desired retention everywhere, raised to the exam
/// target from the final week before an exam on. The exam target never lowers the desired one.
fn session_retention(study: &Study, scope: &Scope, now: OffsetDateTime) -> f64 {
    match scope {
        Scope::Exam(exam) if in_exam_window(now.date(), exam.date) => {
            study.desired_retention.max(study.exam_retention)
        }
        _ => study.desired_retention,
    }
}

/// Whether `today` falls in the last week before `exam`, the exam day included. Mirrors
/// [`ExamPlan::retention_on`] with the configured targets instead of the built-in ones.
fn in_exam_window(today: time::Date, exam: time::Date) -> bool {
    (0..=EXAM_WINDOW_DAYS).contains(&(exam - today).whole_days())
}

/// The limits an exam plan is judged against: the vault's own new-card limit and base retention.
fn plan_config(study: &Study) -> PlanConfig {
    PlanConfig {
        base_retention: study.desired_retention,
        daily_new_limit: study.new_cards_per_day,
    }
}

/// Up to [`MOCK_CARDS`] cards in an order that changes from day to day but not within one, so a
/// repeated mock exam the same day asks the same questions.
fn mock_sample(mut cards: Vec<CardView>, now: OffsetDateTime) -> Vec<CardView> {
    let day = now.date().to_julian_day().to_string();
    cards.sort_by_cached_key(|card| fnv(&[&day, &card.key]));
    cards.truncate(MOCK_CARDS);
    cards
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

/// Reads one note and returns its cards and its tags. The note is never written.
fn note_cards(
    fs: &LocalFs,
    note: &str,
    sidecar: &Sidecar,
    fresh: &mut Vec<Entry>,
) -> Result<(Vec<CardView>, Vec<String>), String> {
    let path = VaultPath::new(note).map_err(|error| error.to_string())?;
    let bytes = block_on(fs.read(&path)).map_err(|error| error.to_string())?;
    let source = String::from_utf8(bytes).map_err(|_| "not valid UTF-8".to_owned())?;
    // A note that never mentions the tag cannot hold cards, so most of a vault costs one read.
    if !source.contains("flashcards") {
        return Ok((Vec::new(), Vec::new()));
    }
    let cards = identify(&source, &path, sidecar, fresh);
    Ok((cards, note_tags(&source)))
}

/// The tags of a note, in the body and in a frontmatter `tags` or `tag` property, without `#`.
fn note_tags(source: &str) -> Vec<String> {
    let document = core_markdown::parse(source);
    let mut tags: Vec<String> = core_markdown::tags(&document)
        .into_iter()
        .map(str::to_owned)
        .collect();
    for (key, value) in &document.properties {
        if !key.eq_ignore_ascii_case("tags") && !key.eq_ignore_ascii_case("tag") {
            continue;
        }
        let values = match value {
            PropertyValue::Text(text) => text.split(',').map(str::to_owned).collect(),
            PropertyValue::List(items) => items.clone(),
            _ => Vec::new(),
        };
        tags.extend(
            values
                .iter()
                .map(|tag| tag.trim().trim_start_matches('#').to_owned())
                .filter(|tag| !tag.is_empty()),
        );
    }
    tags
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

fn exams_path() -> VaultPath {
    VaultPath::new(EXAMS_PATH).expect("the exam file path is valid")
}

/// The exams in `.app/study/exams.jsonl`. A missing file holds none.
fn read_exams(fs: &LocalFs) -> Result<Vec<Exam>, String> {
    match block_on(fs.read(&exams_path())) {
        Ok(bytes) => Ok(Exam::parse_all(&String::from_utf8_lossy(&bytes))),
        Err(VaultError::NotFound { .. }) => Ok(Vec::new()),
        Err(error) => Err(format!("{EXAMS_PATH}: {error}")),
    }
}

/// Appends one exam line, a new or edited exam or a removal. Earlier lines stay, so another
/// device's exams merge like reviews do.
pub fn append_exam_line(root: &Path, line: String) -> Result<(), String> {
    let fs = open(root)?;
    update(&fs, &exams_path(), |current| {
        append_lines(current, std::slice::from_ref(&line))
    })
    .map_err(|error| format!("{EXAMS_PATH}: {error}"))
}

/// A random id for a new exam, from std's per-process hasher keys.
pub fn exam_id(name: &str, now: OffsetDateTime) -> String {
    let state = std::hash::RandomState::new();
    format!(
        "{:016x}",
        state.hash_one((name, now.unix_timestamp_nanos()))
    )
}

/// An exam and where its plan stands today.
#[derive(Clone, Debug, PartialEq)]
pub struct ExamRow {
    pub exam: Exam,
    pub plan: ExamPlan,
    /// Reviews due today among the exam's cards: the estimated workload.
    pub due_today: usize,
}

/// A folder, nested flashcard tag, or the root notes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeckSummary {
    pub name: String,
    pub subject: Subject,
    pub total: usize,
    pub due: usize,
    pub new_cards: usize,
    pub mature: usize,
}

pub const ROOT_DECK: &str = "/";

/// The exams and the vault's study progress.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overview {
    pub exams: Vec<ExamRow>,
    pub decks: Vec<DeckSummary>,
    pub progress: Progress,
    /// Cards in the vault.
    pub cards: usize,
    /// Daily review counts for the trailing [`HEATMAP_DAYS`] days, oldest first.
    pub activity: Vec<ActivityDay>,
    /// Observed retention of each folder and exam over the last [`RETENTION_DAYS`] days, by
    /// name.
    pub retention: Vec<SubjectRetention>,
    /// Cards due on each of the coming [`FORECAST_DAYS`] days, starting today.
    pub forecast: Vec<ForecastDay>,
    pub skipped: Vec<String>,
}

/// Reads every note and the logs to plan each exam and measure progress. Notes and the sidecar
/// are only read: a card without a recorded id is counted under the id it would get.
///
/// The plans judge the exams against the default new-card limit; [`overview_with_config`] uses the
/// vault's study settings instead.
#[cfg(test)]
pub fn overview(root: &Path, now: OffsetDateTime) -> Result<Overview, String> {
    overview_with_config(root, now, &Study::default())
}

/// The same overview, with the vault's study settings driving the schedule and the plans.
pub fn overview_with_config(
    root: &Path,
    now: OffsetDateTime,
    study: &Study,
) -> Result<Overview, String> {
    let fs = open(root)?;
    let sidecar = read_sidecar(&fs)?;
    let mut notes: Vec<NoteCards> = Vec::new();
    let mut overview = Overview::default();
    for note in list_notes(&fs)? {
        match note_cards(&fs, &note, &sidecar, &mut Vec::new()) {
            Ok((cards, tags)) => {
                let keys = cards.into_iter().map(|card| card.key).collect();
                notes.push((note, tags, keys));
            }
            Err(error) => overview.skipped.push(format!("{note}: {error}")),
        }
    }
    let log = read_log(&fs)?;
    let states = log.rebuild(&Scheduler::new().with_desired_retention(study.desired_retention));
    let all: Vec<String> = notes.iter().flat_map(|(_, _, keys)| keys.clone()).collect();
    overview.cards = all.len();
    overview.decks = decks(&notes, &states, day_end(now));
    overview.progress = Progress::build(&log, &states, &all, now.date());
    overview.activity = ActivityDay::heatmap(&log, HEATMAP_DAYS, now);
    overview.forecast = ForecastDay::build(&all, &states, now, FORECAST_DAYS);
    let exams = read_exams(&fs)?;
    overview.retention = SubjectRetention::build(
        &log,
        &card_subjects(&notes, &exams),
        RetentionWindow::Trailing {
            today: now.date(),
            days: usize::try_from(RETENTION_DAYS).unwrap_or_default(),
        },
    );
    for exam in exams {
        let keys: Vec<String> = notes
            .iter()
            .filter(|(note, tags, _)| exam.subject.contains(note, tags))
            .flat_map(|(_, _, keys)| keys.clone())
            .collect();
        let plan = ExamPlan::new(&keys, &states, now.date(), exam.date, plan_config(study));
        let due_today = keys
            .iter()
            .filter_map(|key| states.get(key))
            .filter(|state| state.due < day_end(now))
            .count();
        overview.exams.push(ExamRow {
            plan,
            exam,
            due_today,
        });
    }
    Ok(overview)
}

type NoteCards = (String, Vec<String>, Vec<String>);

fn decks(
    notes: &[NoteCards],
    states: &BTreeMap<String, CardState>,
    end: OffsetDateTime,
) -> Vec<DeckSummary> {
    let mut decks = BTreeMap::<String, DeckSummary>::new();
    for (note, tags, _) in notes.iter().filter(|(_, _, keys)| !keys.is_empty()) {
        let (name, folder) = match note.split_once('/') {
            Some((folder, _)) => (format!("{folder}/"), Some(folder)),
            None => (ROOT_DECK.to_owned(), None),
        };
        let deck = decks.entry(name.clone()).or_insert_with(|| DeckSummary {
            name,
            subject: Subject {
                folders: folder.into_iter().map(str::to_owned).collect(),
                ..Subject::default()
            },
            ..DeckSummary::default()
        });
        if folder.is_none() {
            deck.subject.notes.push(note.clone());
        }
        for tag in tags.iter().map(|tag| tag.to_ascii_lowercase()) {
            if tag
                .strip_prefix("flashcards/")
                .is_some_and(|suffix| !suffix.is_empty())
            {
                let name = format!("#{tag}");
                decks.entry(name.clone()).or_insert_with(|| DeckSummary {
                    name,
                    subject: Subject {
                        tags: vec![tag],
                        ..Subject::default()
                    },
                    ..DeckSummary::default()
                });
            }
        }
    }
    for (note, tags, keys) in notes.iter().filter(|(_, _, keys)| !keys.is_empty()) {
        let folder = note
            .split_once('/')
            .map_or_else(|| ROOT_DECK.to_owned(), |(folder, _)| format!("{folder}/"));
        let mut names = HashSet::from([folder]);
        for tag in tags.iter().map(|tag| tag.to_ascii_lowercase()) {
            if let Some(suffix) = tag.strip_prefix("flashcards/") {
                let prefix_ends = suffix
                    .match_indices('/')
                    .map(|(end, _)| end)
                    .chain([suffix.len()]);
                names.extend(prefix_ends.map(|end| format!("#flashcards/{}", &suffix[..end])));
            }
        }
        let (mut due, mut new_cards, mut mature) = (0, 0, 0);
        for key in keys {
            match states.get(key) {
                Some(state) => {
                    due += usize::from(state.due < end);
                    mature += usize::from(state.interval_days() >= core_review::MATURE_DAYS);
                }
                None => new_cards += 1,
            }
        }
        for name in names {
            if let Some(deck) = decks.get_mut(&name) {
                deck.total += keys.len();
                deck.due += due;
                deck.new_cards += new_cards;
                deck.mature += mature;
            }
        }
    }
    let mut decks: Vec<_> = decks.into_values().collect();
    decks.sort_by(|left, right| {
        (right.due + right.new_cards)
            .cmp(&(left.due + left.new_cards))
            .then_with(|| left.name.cmp(&right.name))
    });
    decks
}

/// Which cards each subject of the retention table holds: the top folder of the card's note, and
/// the name of every exam whose subject covers it. A card without a folder and outside every exam
/// has no subject, and a card in two of them counts for both.
fn card_subjects(notes: &[NoteCards], exams: &[Exam]) -> BTreeMap<String, Vec<String>> {
    let mut subjects: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (note, tags, keys) in notes {
        let folder = note.split_once('/').map(|(folder, _)| folder);
        let names: Vec<&str> = exams
            .iter()
            .filter(|exam| !exam.name.is_empty() && exam.subject.contains(note, tags))
            .map(|exam| exam.name.as_str())
            .collect();
        for key in keys {
            let subjects = subjects.entry(key.clone()).or_default();
            for name in folder.into_iter().chain(names.iter().copied()) {
                if !subjects.iter().any(|known| known.as_str() == name) {
                    subjects.push(name.to_owned());
                }
            }
        }
    }
    subjects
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
        let loaded = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        assert_eq!(loaded.new, 2);
        assert_eq!(loaded.due, 0);
        assert_eq!(loaded.cards.len(), 2);
        assert!(loaded.cards[0].key.starts_with("Locks.md#^s-"));
        assert_eq!(vault.read("Locks.md"), NOTE, "notes are never written");
        assert_eq!(vault.read(SIDECAR_PATH).lines().count(), 2);
        assert_eq!(vault.read("Plain.md"), "No cards here :: but no tag\n");

        let again = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        assert_eq!(again.cards, loaded.cards, "ids are stable across loads");
    }

    #[test]
    fn ids_written_in_a_note_are_kept_and_edits_keep_the_sidecar_id() {
        let vault = Temp::new("ids");
        vault.write("Own.md", "#flashcards\n\nA :: B ^c-1234\n");
        vault.write("Locks.md", NOTE);
        let config = QueueConfig::default();
        let first = load(&vault.0, &Scope::Vault, Mode::Review, NOW, &config, true).unwrap();
        assert!(first.cards.iter().any(|card| card.key == "Own.md#^c-1234"));
        assert_eq!(vault.read(SIDECAR_PATH).lines().count(), 2, "only Locks.md");

        // An edited answer keeps the card and its id.
        vault.write("Locks.md", &NOTE.replace("A lock", "A mutual lock"));
        let edited = load(&vault.0, &Scope::Vault, Mode::Review, NOW, &config, true).unwrap();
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
        let loaded = load(&vault.0, &Scope::Vault, Mode::Review, NOW, config, true).unwrap();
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
            let loaded = load(&vault.0, &Scope::Vault, Mode::Review, NOW, &config, true).unwrap();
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
            let loaded = load(&vault.0, &Scope::Vault, Mode::Review, NOW, &config, true).unwrap();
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
        let loaded = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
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
            load(
                &vault.0,
                &Scope::Vault,
                Mode::Review,
                NOW,
                &QueueConfig::default(),
                true,
            )
            .unwrap();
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

        let loaded = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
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
        let loaded = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        assert_eq!(loaded.cards.len(), 2);
        assert!(loaded.cards.iter().all(|card| !card.key.ends_with("#^s-1")));
    }

    #[test]
    fn two_interleaved_writers_keep_every_review() {
        let vault = vault();
        let first = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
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
        let loaded = load(
            &vault.0,
            &note,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        assert_eq!(loaded.cards.len(), 1);

        let missing = Scope::Note("Gone.md".to_owned());
        let loaded = load(
            &vault.0,
            &missing,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        assert!(loaded.cards.is_empty());
        assert_eq!(loaded.skipped.len(), 1);
    }

    #[test]
    fn ratings_round_trip_through_the_log_and_resume_the_session() {
        let vault = vault();
        let config = QueueConfig::default();
        let first = load(&vault.0, &Scope::Vault, Mode::Review, NOW, &config, true).unwrap();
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
        let resumed = load(&vault.0, &Scope::Vault, Mode::Review, NOW, &config, true).unwrap();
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
        let done = load(&vault.0, &Scope::Vault, Mode::Review, NOW, &config, true).unwrap();
        assert!(done.cards.is_empty(), "nothing is due: all later");
        assert_eq!(done.later, 2);
    }

    #[test]
    fn cards_come_due_on_a_later_day() {
        let vault = vault();
        let config = QueueConfig::default();
        let first = load(&vault.0, &Scope::Vault, Mode::Review, NOW, &config, true).unwrap();
        let key = first.cards[0].key.clone();
        append_review(&vault.0, record(&key, Rating::Easy, NOW, 0).unwrap()).unwrap();
        let later = NOW + time::Duration::days(60);
        let loaded = load(&vault.0, &Scope::Vault, Mode::Review, later, &config, true).unwrap();
        assert_eq!(loaded.due, 1);
        assert_eq!(loaded.cards[0].key, key, "the overdue card leads the queue");
    }

    #[test]
    fn unknown_log_lines_survive_an_append() {
        let vault = vault();
        vault.write(REVIEWS_PATH, "not json at all\n");
        let first = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        let key = first.cards[0].key.clone();
        append_review(&vault.0, record(&key, Rating::Hard, NOW, 0).unwrap()).unwrap();
        let log = vault.read(REVIEWS_PATH);
        assert!(log.contains("not json at all"));
        assert!(log.contains(&key));
    }

    #[test]
    fn a_changed_note_refreshes_to_its_current_cards() {
        let vault = vault();
        let first = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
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

    fn subject_vault() -> Temp {
        let vault = Temp::new("subjects");
        vault.write("Bio/Cells.md", "#flashcards\n\nCell :: Unit of life\n");
        vault.write("Bio/Deep/Dna.md", "#flashcards\n\nDNA :: A molecule\n");
        vault.write(
            "Chem.md",
            "---\ntags: [exam/midterm]\n---\n#flashcards\n\nH2O :: Water\n",
        );
        vault.write("Biology.md", "#flashcards\n\nNot :: In Bio/\n");
        vault
    }

    fn fronts(loaded: &Loaded) -> Vec<String> {
        let mut fronts: Vec<String> = loaded.cards.iter().map(|c| c.front.clone()).collect();
        fronts.sort();
        fronts
    }

    #[test]
    fn a_subject_scope_takes_folders_and_tags() {
        let vault = subject_vault();
        let config = QueueConfig::default();
        let load_subject = |text: &str| {
            let scope = Scope::Subject(Subject::parse(text));
            load(&vault.0, &scope, Mode::Review, NOW, &config, true).unwrap()
        };
        assert_eq!(fronts(&load_subject("Bio/")), ["Cell", "DNA"]);
        assert_eq!(
            fronts(&load_subject("#exam")),
            ["H2O"],
            "nested frontmatter tag"
        );
        assert_eq!(fronts(&load_subject("Bio/Deep, Chem.md")), ["DNA", "H2O"]);
        assert!(load_subject("#nothing").cards.is_empty());
    }

    #[test]
    fn a_quick_review_takes_every_card_in_note_order_even_when_none_is_due() {
        let vault = vault();
        let config = QueueConfig::default();
        let scope = Scope::Note("Locks.md".to_owned());
        let first = load(&vault.0, &scope, Mode::Review, NOW, &config, true).unwrap();
        for card in &first.cards {
            append_review(&vault.0, record(&card.key, Rating::Easy, NOW, 0).unwrap()).unwrap();
        }
        let log = vault.read(REVIEWS_PATH);
        let review = load(&vault.0, &scope, Mode::Review, NOW, &config, true).unwrap();
        assert!(review.cards.is_empty(), "nothing is due");
        let quick = load(&vault.0, &scope, Mode::Quick, NOW, &config, true).unwrap();
        let order: Vec<&str> = quick.cards.iter().map(|c| c.front.as_str()).collect();
        assert_eq!(order, ["Mutex", "Semaphore"]);
        assert_eq!(quick.cards[1].line, 3, "the card knows its line");
        assert_eq!(
            vault.read(REVIEWS_PATH),
            log,
            "loading never writes the log"
        );
    }

    #[test]
    fn a_mock_exam_samples_a_stable_set_per_day() {
        let vault = Temp::new("mock");
        let lines: String = (0..MOCK_CARDS + 5)
            .map(|i| format!("Q{i} :: A{i}\n"))
            .collect();
        vault.write("Many.md", &format!("#flashcards\n\n{lines}"));
        let config = QueueConfig::default();
        let mock = |now| load(&vault.0, &Scope::Vault, Mode::Mock, now, &config, true).unwrap();
        let first = mock(NOW);
        assert_eq!(first.cards.len(), MOCK_CARDS);
        assert_eq!(first.cards, mock(NOW + time::Duration::hours(1)).cards);
        assert_ne!(first.cards, mock(NOW + time::Duration::days(1)).cards);
    }

    #[test]
    fn an_exam_session_follows_its_plan_and_the_overview_reports_it() {
        let vault = Temp::new("exam");
        let lines: String = (0..90).map(|i| format!("Q{i} :: A{i}\n")).collect();
        vault.write("Bio/Many.md", &format!("#flashcards\n\n{lines}"));
        vault.write("Other.md", "#flashcards\n\nX :: Y\n");
        let exam = Exam {
            id: "e1".to_owned(),
            name: "Midterm".to_owned(),
            date: NOW.date() + time::Duration::days(3),
            subject: Subject::parse("Bio/"),
            priority_notes: Vec::new(),
        };
        append_exam_line(&vault.0, exam.to_jsonl()).unwrap();
        let config = QueueConfig::default();
        let scope = Scope::Exam(exam.clone());
        let loaded = load(&vault.0, &scope, Mode::Review, NOW, &config, true).unwrap();
        assert_eq!(loaded.new, 30, "90 new cards in 3 days");
        let far = Scope::Exam(Exam {
            date: NOW.date() + time::Duration::days(300),
            ..exam.clone()
        });
        let loaded = load(&vault.0, &far, Mode::Review, NOW, &config, true).unwrap();
        assert_eq!(loaded.new, 20, "a far exam keeps the usual limit");

        let overview = overview(&vault.0, NOW).unwrap();
        assert_eq!(overview.cards, 91);
        assert_eq!(overview.progress.new, 91);
        let [row] = &overview.exams[..] else {
            panic!("one exam");
        };
        assert_eq!(row.exam, exam);
        assert_eq!(row.plan.new_cards, 90);
        assert_eq!(row.plan.new_cards_per_day(), 30);
        assert!(!row.plan.is_feasible(), "30 a day is over the limit of 20");

        // A deadline it cannot meet at all: tomorrow.
        let tight = Exam {
            date: NOW.date() + time::Duration::days(1),
            ..exam.clone()
        };
        append_exam_line(&vault.0, tight.to_jsonl()).unwrap();
        let row = &overview_rows(&vault)[0];
        assert!(!row.plan.is_feasible());
        assert_eq!(row.plan.new_cards_per_day(), 90);

        append_exam_line(&vault.0, Exam::removal("e1")).unwrap();
        assert!(overview_rows(&vault).is_empty());
        assert_eq!(
            vault.read(EXAMS_PATH).lines().count(),
            3,
            "lines are only appended"
        );
        assert!(
            !vault.read("Bio/Many.md").contains('^'),
            "notes are never written"
        );
    }

    #[test]
    fn the_daily_new_card_limit_comes_from_the_settings() {
        let vault = Temp::new("limit");
        let lines: String = (0..30).map(|i| format!("Q{i} :: A{i}\n")).collect();
        vault.write("Many.md", &format!("#flashcards\n\n{lines}"));
        let config = QueueConfig::default();
        let study = Study {
            new_cards_per_day: 5,
            ..Study::default()
        };
        let loaded = load_with_config(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &config,
            true,
            &study,
        )
        .unwrap();
        assert_eq!(loaded.new, 5);
        assert_eq!(loaded.cards.len(), 5);

        let default = load_with_config(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &config,
            true,
            &Study::default(),
        )
        .unwrap();
        assert_eq!(default.new, 20, "the default is 20 new cards");
    }

    #[test]
    fn the_desired_retention_schedules_the_cards() {
        let vault = vault();
        let scope = Scope::Vault;
        let first = load(
            &vault.0,
            &scope,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        for card in &first.cards {
            append_review(&vault.0, record(&card.key, Rating::Good, NOW, 0).unwrap()).unwrap();
        }

        // A Good card's first interval is 1 day at 99% and 14 days at 70%.
        let later = NOW + time::Duration::days(5);
        let strict = Study {
            desired_retention: 0.99,
            ..Study::default()
        };
        let soon = load_with_config(
            &vault.0,
            &scope,
            Mode::Review,
            later,
            &QueueConfig::default(),
            true,
            &strict,
        )
        .unwrap();
        assert_eq!(soon.due, 2, "99% brings the cards back after a day");

        let relaxed = Study {
            desired_retention: 0.70,
            ..Study::default()
        };
        let calm = load_with_config(
            &vault.0,
            &scope,
            Mode::Review,
            later,
            &QueueConfig::default(),
            true,
            &relaxed,
        )
        .unwrap();
        assert_eq!(calm.due, 0);
        assert_eq!(calm.later, 2, "70% schedules the cards two weeks out");
    }

    #[test]
    fn the_exam_retention_raises_the_final_week_target() {
        let vault = Temp::new("exam-retention");
        vault.write("Bio/Cells.md", "#flashcards\n\nCell :: Unit of life\n");
        let exam = Exam {
            id: "e1".to_owned(),
            name: "Midterm".to_owned(),
            date: NOW.date() + time::Duration::days(3),
            subject: Subject::parse("Bio/"),
            priority_notes: Vec::new(),
        };
        let study = Study {
            desired_retention: 0.70,
            exam_retention: 0.99,
            ..Study::default()
        };
        let scope = Scope::Exam(exam.clone());
        let config = QueueConfig::default();
        let first =
            load_with_config(&vault.0, &scope, Mode::Review, NOW, &config, true, &study).unwrap();
        let card = first.cards[0].clone();
        append_review(&vault.0, record(&card.key, Rating::Good, NOW, 0).unwrap()).unwrap();

        // Two days later the exam is inside its final week: the exam target schedules the card
        // back after one day, while the desired retention still has thirteen days to go.
        let later = NOW + time::Duration::days(2);
        let boosted =
            load_with_config(&vault.0, &scope, Mode::Review, later, &config, true, &study).unwrap();
        assert_eq!(boosted.due, 1, "the final week uses the exam retention");
        let exam_scheduler = Scheduler::new().with_desired_retention(study.exam_retention);
        assert_eq!(card.maturity, CardMaturity::New);
        assert_eq!(
            card.intervals,
            Some(exam_scheduler.preview_intervals(None, NOW))
        );
        let previous = exam_scheduler.review(None, Rating::Good, NOW);
        assert_eq!(boosted.cards[0].maturity, CardMaturity::Learning);
        assert_eq!(
            boosted.cards[0].intervals,
            Some(exam_scheduler.preview_intervals(Some(&previous), later))
        );
        for mode in [Mode::Quick, Mode::Mock] {
            let session =
                load_with_config(&vault.0, &scope, mode, later, &config, false, &study).unwrap();
            assert!(session.cards[0].intervals.is_none());
        }
        let vault_scope = load_with_config(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            later,
            &config,
            true,
            &study,
        )
        .unwrap();
        assert_eq!(
            vault_scope.due, 0,
            "outside the exam the desired retention applies"
        );
        assert_eq!(vault_scope.later, 1);
    }

    #[test]
    fn the_exam_window_target_never_lowers_the_desired_retention() {
        let today = NOW.date();
        let exam = Exam {
            id: "e1".to_owned(),
            name: "Midterm".to_owned(),
            date: today + time::Duration::days(2),
            subject: Subject::default(),
            priority_notes: Vec::new(),
        };
        let near = Scope::Exam(exam.clone());
        let far = Scope::Exam(Exam {
            date: today + time::Duration::days(30),
            ..exam.clone()
        });
        let past = Scope::Exam(Exam {
            date: today - time::Duration::days(1),
            ..exam
        });

        let study = Study::default();
        assert_eq!(session_retention(&study, &near, NOW), 0.95);
        assert_eq!(session_retention(&study, &far, NOW), 0.90);
        assert_eq!(session_retention(&study, &past, NOW), 0.90);

        let gentle = Study {
            desired_retention: 0.97,
            exam_retention: 0.80,
            ..Study::default()
        };
        assert_eq!(session_retention(&gentle, &near, NOW), 0.97);
    }

    #[test]
    fn the_overview_judges_the_plan_against_the_configured_limit() {
        let vault = Temp::new("plan-config");
        let lines: String = (0..90).map(|i| format!("Q{i} :: A{i}\n")).collect();
        vault.write("Bio/Many.md", &format!("#flashcards\n\n{lines}"));
        let exam = Exam {
            id: "e1".to_owned(),
            name: "Midterm".to_owned(),
            date: NOW.date() + time::Duration::days(3),
            subject: Subject::parse("Bio/"),
            priority_notes: Vec::new(),
        };
        append_exam_line(&vault.0, exam.to_jsonl()).unwrap();

        let strict = Study {
            new_cards_per_day: 20,
            ..Study::default()
        };
        let overview = overview_with_config(&vault.0, NOW, &strict).unwrap();
        let row = &overview.exams[0];
        assert_eq!(row.plan.new_cards_per_day(), 30);
        assert!(!row.plan.is_feasible(), "30 a day is over the limit of 20");

        let generous = Study {
            new_cards_per_day: 40,
            desired_retention: 0.85,
            ..Study::default()
        };
        let overview = overview_with_config(&vault.0, NOW, &generous).unwrap();
        let row = &overview.exams[0];
        assert!(row.plan.is_feasible(), "40 a day covers 30");
        assert_eq!(row.plan.config.daily_new_limit, 40);
        assert_eq!(row.plan.config.base_retention, 0.85);
    }

    fn overview_rows(vault: &Temp) -> Vec<ExamRow> {
        overview(&vault.0, NOW).unwrap().exams
    }

    fn review(vault: &Temp, key: &str, rating: Rating, at: OffsetDateTime) {
        append_review(&vault.0, record(key, rating, at, 0).unwrap()).unwrap();
    }

    #[test]
    fn the_overview_reports_activity_retention_and_the_forecast() {
        let vault = Temp::new("analytics");
        vault.write(
            "Bio/Cells.md",
            "#flashcards\n\nCell :: Unit\nWall :: Membrane\n",
        );
        vault.write("Root.md", "#flashcards\n\nRoot :: Card\n");
        let exam = Exam {
            id: "e1".to_owned(),
            name: "Midterm".to_owned(),
            date: NOW.date() + time::Duration::days(20),
            subject: Subject::parse("Bio/"),
            priority_notes: Vec::new(),
        };
        append_exam_line(&vault.0, exam.to_jsonl()).unwrap();

        let loaded = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        let key = |front: &str| {
            loaded
                .cards
                .iter()
                .find(|card| card.front == front)
                .expect("the card was loaded")
                .key
                .clone()
        };
        let cell = key("Cell");
        let root = key("Root");
        review(&vault, &cell, Rating::Good, NOW - time::Duration::days(2));
        review(&vault, &cell, Rating::Again, NOW - time::Duration::days(1));
        review(&vault, &root, Rating::Good, NOW - time::Duration::days(40));

        let overview = overview(&vault.0, NOW).unwrap();
        assert_eq!(overview.cards, 3);

        assert_eq!(overview.activity.len(), HEATMAP_DAYS);
        assert_eq!(overview.activity.len(), 84);
        assert_eq!(overview.activity[83].date, NOW.date(), "today is last");
        assert_eq!(
            overview.activity[83].date - overview.activity[0].date,
            time::Duration::days(83)
        );
        let reviewed: usize = overview.activity.iter().map(|day| day.reviews).sum();
        assert_eq!(reviewed, 3, "all three reviews fall in the 12 weeks");
        let yesterday = overview
            .activity
            .iter()
            .find(|day| day.date == NOW.date().previous_day().unwrap())
            .expect("yesterday");
        assert_eq!((yesterday.reviews, yesterday.again), (1, 1));

        assert_eq!(
            overview
                .retention
                .iter()
                .map(|row| row.subject.as_str())
                .collect::<Vec<_>>(),
            ["Bio", "Midterm"],
            "the folder and the exam over it are the subjects"
        );
        for row in &overview.retention {
            assert_eq!((row.reviews, row.passed), (2, 1));
            assert_eq!(row.retention, Some(0.5));
        }

        assert_eq!(overview.forecast.len(), FORECAST_DAYS);
        assert_eq!(overview.forecast[0].date, NOW.date());
        let due: usize = overview.forecast.iter().map(|day| day.due).sum();
        assert_eq!(
            due, 1,
            "the card due today counts on its day, not as overdue"
        );
        assert_eq!(overview.forecast[0].overdue, 1, "the card from 40 days ago");
    }

    #[test]
    fn an_exam_puts_the_cards_of_its_priority_notes_first() {
        let vault = Temp::new("priority");
        vault.write("Alpha.md", "#flashcards\n\nA1 :: 1\nA2 :: 2\n");
        vault.write("Zeta.md", "#flashcards\n\nZ1 :: 1\n");
        let exam = |notes: &[&str]| {
            Exam {
                id: "e1".to_owned(),
                name: "Final".to_owned(),
                date: NOW.date() + time::Duration::days(10),
                subject: Subject::parse("#flashcards"),
                priority_notes: Vec::new(),
            }
            .with_priority_notes(notes.iter().copied())
        };
        let order = |exam: Exam| {
            let loaded = load(
                &vault.0,
                &Scope::Exam(exam),
                Mode::Review,
                NOW,
                &QueueConfig::default(),
                true,
            )
            .unwrap();
            loaded
                .cards
                .into_iter()
                .map(|card| (card.note, card.front))
                .collect::<Vec<_>>()
        };

        let plain = order(exam(&[]));
        assert_eq!(plain[0].0, "Alpha.md");
        assert_eq!(plain[2].0, "Zeta.md");
        let prioritized = order(exam(&["Zeta.md"]));
        assert_eq!(
            prioritized[0],
            ("Zeta.md".to_owned(), "Z1".to_owned()),
            "the priority note leads the new cards"
        );
        assert_eq!(prioritized[1..], plain[..2]);
        assert_eq!(
            order(exam(&["Missing.md"])),
            plain,
            "a note with no cards changes nothing"
        );

        // The same holds for cards that are already due: the priority group leads even when the
        // rest is more overdue.
        let mut keys: Vec<String> = Vec::new();
        for note in ["Alpha.md", "Zeta.md"] {
            keys.extend(
                refresh_note(&vault.0, note)
                    .unwrap()
                    .into_iter()
                    .map(|card| card.key),
            );
        }
        for key in &keys {
            let days = if key.starts_with("Zeta") { 60 } else { 90 };
            review(&vault, key, Rating::Good, NOW - time::Duration::days(days));
        }
        let due = order(exam(&["Zeta.md"]));
        assert_eq!(due[0].0, "Zeta.md", "a priority card leads the due list");
        assert!(
            due[1..].iter().all(|(note, _)| note == "Alpha.md"),
            "the rest keeps its overdue order"
        );
    }

    #[test]
    fn decks_count_matching_cards_once_and_sort_by_workload() {
        let vault = Temp::new("decks");
        vault.write(
            "Bio/Cells.md",
            "#flashcards/bio #flashcards/bio/cells\n\nCell :: Unit ^c-ce11\n",
        );
        vault.write("Root.md", "#flashcards/bio/cells\n\nRoot :: Card ^c-1007\n");
        vault.write("Other/Plain.md", "No flashcards here.\n");
        let key = "Bio/Cells.md#^c-ce11";
        review(&vault, key, Rating::Easy, NOW - time::Duration::days(70));
        review(&vault, key, Rating::Good, NOW - time::Duration::days(45));

        let overview = overview(&vault.0, NOW).unwrap();
        let names: Vec<_> = overview
            .decks
            .iter()
            .map(|deck| deck.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["#flashcards/bio", "#flashcards/bio/cells", "/", "Bio/"]
        );
        for deck in &overview.decks[..2] {
            assert_eq!(
                (deck.total, deck.due, deck.new_cards, deck.mature),
                (2, 0, 1, 1)
            );
        }
        let root = &overview.decks[2];
        assert_eq!(root.subject.notes, ["Root.md"]);
        assert_eq!(root.total, 1);
        assert_eq!(overview.decks[3].subject.folders, ["Bio"]);
    }

    #[test]
    fn an_empty_vault_loads_an_empty_queue() {
        let vault = Temp::new("empty");
        let loaded = load(
            &vault.0,
            &Scope::Vault,
            Mode::Review,
            NOW,
            &QueueConfig::default(),
            true,
        )
        .unwrap();
        assert_eq!(loaded, Loaded::default());
    }
}
