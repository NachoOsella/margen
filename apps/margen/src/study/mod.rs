//! The study session: flashcards from a note or the whole vault, reviewed in an overlay.
//!
//! Cards come from `core-study` and the schedule from `core-review`; [`store`] moves the bytes.
//! Loading cards and re-reading a note run on one worker thread, so the UI thread does not wait for
//! them. A rating is appended to `.app/study/reviews.jsonl` before the next card appears: it is a
//! few bytes, and a review that only lived in a queue was lost when the app quit. Headless runs
//! execute the worker jobs inline so a snapshot is deterministic.
//!
//! The review log is private data. Nothing here logs card text, ratings or the log's contents.

mod store;
mod view;

use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use core_review::{QueueConfig, Rating};
use rune::{Key, KeyEvent, Tx, Waker};
use time::OffsetDateTime;

use crate::State;
use crate::commands::Command;
pub use store::{CardView, Loaded, Scope};
pub use view::view;

/// The ratings in key order: `1` through `4`.
const RATINGS: [Rating; 4] = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];

enum Job {
    Load {
        root: PathBuf,
        scope: Scope,
        generation: u64,
        purpose: Purpose,
    },
    Refresh {
        root: PathBuf,
        note: String,
        generation: u64,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// Start a session from the result.
    Session,
    /// Only report how many cards are due. The notes are not modified.
    Count,
}

enum Message {
    Loaded {
        generation: u64,
        purpose: Purpose,
        scope: Scope,
        result: Result<Loaded, String>,
    },
    Refreshed {
        generation: u64,
        note: String,
        result: Result<Vec<CardView>, String>,
    },
}

#[derive(Default)]
struct Inbox {
    messages: Vec<Message>,
    waker: Option<Waker>,
}

fn now() -> OffsetDateTime {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    OffsetDateTime::from_unix_timestamp(i64::try_from(seconds).unwrap_or(i64::MAX))
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

fn run(job: Job) -> Message {
    match job {
        Job::Load {
            root,
            scope,
            generation,
            purpose,
        } => {
            let write_ids = purpose == Purpose::Session;
            let result = store::load(&root, &scope, now(), &QueueConfig::default(), write_ids);
            Message::Loaded {
                generation,
                purpose,
                scope,
                result,
            }
        }
        Job::Refresh {
            root,
            note,
            generation,
        } => Message::Refreshed {
            generation,
            result: store::refresh_note(&root, &note),
            note,
        },
    }
}

/// The overlay's content.
pub enum Overlay {
    Loading(Scope),
    Empty {
        scope: Scope,
        later: usize,
        skipped: usize,
    },
    Error(String),
    Card(Box<Session>),
    Summary(Summary),
}

pub struct Session {
    pub scope: Scope,
    pub cards: Vec<CardView>,
    pub index: usize,
    pub revealed: bool,
    /// Whether the current card was read from its note after the session reached it. A card is
    /// not rateable before that, so a rating never lands on a card that was just deleted.
    confirmed: bool,
    /// Clock reading when the current card appeared, in seconds.
    shown_at: f64,
    pub rated: [usize; 4],
    /// Cards removed because their note changed during the session.
    pub dropped: usize,
    pub skipped: usize,
}

impl Session {
    pub fn current(&self) -> Option<&CardView> {
        self.cards.get(self.index)
    }

    fn summary(&self) -> Summary {
        Summary {
            scope: self.scope.clone(),
            rated: self.rated,
            dropped: self.dropped,
        }
    }
}

#[derive(Clone)]
pub struct Summary {
    pub scope: Scope,
    pub rated: [usize; 4],
    pub dropped: usize,
}

impl Summary {
    pub fn total(&self) -> usize {
        self.rated.iter().sum()
    }
}

#[derive(Default)]
pub struct Study {
    pub overlay: Option<Overlay>,
    /// A review could not be written. The session keeps going, and the overlay says so.
    pub save_error: Option<String>,
    inbox: Arc<Mutex<Inbox>>,
    jobs: Option<mpsc::Sender<Job>>,
    /// Bumped when a session starts or closes, so a late result for an old one is ignored.
    generation: u64,
    /// Run jobs on the calling thread: headless snapshots and tests.
    inline: bool,
}

impl Study {
    pub fn new(inline: bool) -> Self {
        Self {
            inline,
            ..Self::default()
        }
    }

    pub fn set_waker(&self, waker: Waker) {
        self.inbox.lock().unwrap().waker = Some(waker);
    }

    pub fn is_open(&self) -> bool {
        self.overlay.is_some()
    }

    fn submit(&mut self, job: Job) {
        let inbox = Arc::clone(&self.inbox);
        if self.inline {
            deliver(&inbox, run(job));
            return;
        }
        if self.jobs.is_none() {
            let (jobs, incoming) = mpsc::channel::<Job>();
            let worker = Arc::clone(&inbox);
            let served = rune::task::serve("margen-study", incoming, move |job| {
                deliver(&worker, run(job));
                std::ops::ControlFlow::Continue(())
            });
            if served.is_err() {
                self.save_error = Some("could not start the study worker".to_owned());
                return;
            }
            self.jobs = Some(jobs);
        }
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }

    fn take(&self) -> Vec<Message> {
        std::mem::take(&mut self.inbox.lock().unwrap().messages)
    }
}

fn deliver(inbox: &Arc<Mutex<Inbox>>, message: Message) {
    let waker = {
        let mut inbox = inbox.lock().unwrap();
        inbox.messages.push(message);
        inbox.waker.clone()
    };
    if let Some(waker) = waker {
        waker();
    }
}

impl State {
    /// Opens the overlay and queues the load. A second request replaces the first.
    pub fn start_study(&mut self, scope: Scope) {
        self.study.generation += 1;
        self.study.save_error = None;
        self.study.overlay = Some(Overlay::Loading(scope.clone()));
        let job = Job::Load {
            root: self.root.clone(),
            scope,
            generation: self.study.generation,
            purpose: Purpose::Session,
        };
        self.study.submit(job);
    }

    /// Reports the due and new counts for the vault as a notice.
    pub fn count_due_cards(&mut self) {
        let job = Job::Load {
            root: self.root.clone(),
            scope: Scope::Vault,
            generation: self.study.generation,
            purpose: Purpose::Count,
        };
        self.study.submit(job);
    }

    pub fn close_study(&mut self) {
        self.study.generation += 1;
        self.study.overlay = None;
    }

    /// Shows the answer of the current card.
    pub fn reveal_card(&mut self) {
        if let Some(Overlay::Card(session)) = &mut self.study.overlay {
            session.revealed = true;
        }
    }

    /// Rates the current card: the record is written to the log and the next card appears. A
    /// rating before the answer is shown, or before the card is confirmed, is ignored.
    pub fn rate_card(&mut self, rating: Rating, clock: f64) {
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        if !session.revealed || !session.confirmed {
            return;
        }
        let Some(card) = session.current() else {
            return;
        };
        let elapsed_ms = ((clock - session.shown_at).max(0.0) * 1000.0) as u64;
        let saved = store::record(&card.key, rating, now(), elapsed_ms)
            .and_then(|record| store::append_review(&self.root, record));
        if let Err(error) = saved {
            self.study.save_error = Some(error);
        }
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        let slot = RATINGS.iter().position(|known| *known == rating);
        if let Some(slot) = slot {
            session.rated[slot] += 1;
        }
        session.index += 1;
        session.revealed = false;
        session.confirmed = false;
        session.shown_at = clock;
        self.after_card_change();
    }

    /// Ends the session when no card is left, and otherwise re-reads the next card's note so an
    /// edit made while the session ran shows up.
    fn after_card_change(&mut self) {
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        let Some(next) = session.current() else {
            let summary = session.summary();
            self.study.overlay = Some(Overlay::Summary(summary));
            return;
        };
        let job = Job::Refresh {
            root: self.root.clone(),
            note: next.note.clone(),
            generation: self.study.generation,
        };
        self.study.submit(job);
    }

    /// Applies finished jobs. Returns whether anything visible changed.
    pub fn drain_study(&mut self, clock: f64) -> bool {
        let messages = self.study.take();
        let changed = !messages.is_empty();
        for message in messages {
            match message {
                Message::Loaded {
                    generation,
                    purpose: Purpose::Count,
                    result,
                    ..
                } => {
                    let _ = generation;
                    self.show_notice(match result {
                        Ok(loaded) => count_notice(&loaded),
                        Err(error) => format!("Could not count cards: {error}"),
                    });
                }
                Message::Loaded {
                    generation,
                    scope,
                    result,
                    ..
                } if generation == self.study.generation => {
                    self.study.overlay = Some(match result {
                        Err(error) => Overlay::Error(error),
                        Ok(loaded) if loaded.cards.is_empty() => Overlay::Empty {
                            scope,
                            later: loaded.later,
                            skipped: loaded.skipped.len(),
                        },
                        Ok(loaded) => {
                            let session = Session {
                                scope,
                                cards: loaded.cards,
                                index: 0,
                                revealed: false,
                                confirmed: true,
                                shown_at: clock,
                                rated: [0; 4],
                                dropped: 0,
                                skipped: loaded.skipped.len(),
                            };
                            Overlay::Card(Box::new(session))
                        }
                    });
                }
                Message::Loaded { .. } => {}
                Message::Refreshed {
                    generation,
                    note,
                    result,
                } if generation == self.study.generation => {
                    self.apply_refresh(&note, result);
                }
                Message::Refreshed { .. } => {}
            }
        }
        changed
    }

    /// Updates the unreviewed cards of `note` to what the note holds now: edited text replaces
    /// the snapshot, and a card whose id is gone, or a note that cannot be read, drops out. The
    /// ratings already given stay in the log either way.
    fn apply_refresh(&mut self, note: &str, result: Result<Vec<CardView>, String>) {
        let Some(Overlay::Card(session)) = &mut self.study.overlay else {
            return;
        };
        let fresh = result.unwrap_or_default();
        let mut kept = Vec::new();
        for (position, card) in std::mem::take(&mut session.cards).into_iter().enumerate() {
            if position < session.index || card.note != note {
                kept.push(card);
            } else if let Some(update) = fresh.iter().find(|candidate| candidate.key == card.key) {
                kept.push(update.clone());
            } else {
                session.dropped += 1;
            }
        }
        session.cards = kept;
        if session.index >= session.cards.len() {
            let summary = session.summary();
            self.study.overlay = Some(Overlay::Summary(summary));
            return;
        }
        // The card now current is confirmed only when this note is its own; otherwise a card from
        // another note moved up and its note is read next.
        session.confirmed = session.current().is_some_and(|card| card.note == note);
        if !session.confirmed {
            self.after_card_change();
        }
    }

    /// Opens the current card's note in the active pane and keeps the session.
    fn open_card_note(&mut self, tx: &mut Tx) {
        let Some(Overlay::Card(session)) = &self.study.overlay else {
            return;
        };
        let Some(note) = session.current().map(|card| card.note.clone()) else {
            return;
        };
        self.close_study();
        self.open_path(&note, false, tx);
    }
}

fn count_notice(loaded: &Loaded) -> String {
    if loaded.due + loaded.new + loaded.later == 0 {
        return "No flashcards in this vault".to_owned();
    }
    format!(
        "{} due, {} new, {} later",
        loaded.due, loaded.new, loaded.later
    )
}

/// Keys while the overlay is open: Space or Enter shows the answer, `1` to `4` rate, `o` opens the
/// note and Escape closes. Every key is consumed so no shell shortcut acts behind the overlay.
pub fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !state.study.is_open() {
        return false;
    }
    let plain = !(event.mods.cmd || event.mods.ctrl || event.mods.alt || event.mods.logo);
    match &event.key {
        Key::Escape => state.close_study(),
        Key::Enter if plain => state.reveal_card(),
        Key::Text(text) if plain => match text.as_str() {
            " " => state.reveal_card(),
            "o" => state.open_card_note(tx),
            digit => {
                let rating = digit.parse::<u8>().ok().and_then(Rating::from_level);
                if let Some(rating) = rating {
                    state.rate_card(rating, tx.clock());
                }
            }
        },
        _ => {}
    }
    true
}

/// The study commands the palette lists.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            "study:note",
            "Study: Review flashcards in this note",
            |state, _| match state.active_path().map(str::to_owned) {
                Some(path) => state.start_study(Scope::Note(path)),
                None => state.show_notice("Open a note to study its flashcards".to_owned()),
            },
        ),
        Command::new(
            "study:vault",
            "Study: Review flashcards in the vault",
            |state, _| {
                state.start_study(Scope::Vault);
            },
        ),
        Command::new("study:due", "Study: Show due card count", |state, _| {
            state.count_due_cards();
        }),
    ]
}

#[cfg(test)]
mod tests;
