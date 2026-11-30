//! Global hotkeys: the vault's bindings, chord sequences and the chord waiting for the rest of
//! its sequence.
//!
//! A hotkey is a sequence of one or more chords, `Mod+K` or `Mod+K Mod+T`. A chord that starts a
//! longer sequence opens a pending state; the next chord either completes a sequence, extends a
//! longer one, or drops the pending state. When the pending state times out, a binding for the
//! chords already pressed runs, as a web app's shortcut timeout does. Escape clears it.

use core_config::{Chord, Keybindings, Platform};

use crate::commands::Command;

/// How long a started sequence waits for its next chord, in seconds.
pub const CHORD_TIMEOUT: f64 = 1.5;

/// What one press did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Run the command at this index of the registry.
    Run(usize),
    /// The press started or extended a sequence.
    Pending,
    /// A sequence was waiting and this chord matched no binding; it was dropped.
    Dropped,
    /// No binding claims the press; the shell handles the key as usual.
    Ignored,
}

struct Pending {
    /// The chords pressed so far.
    chords: Vec<Chord>,
    /// The command a binding for exactly `chords` would run if the timeout passes first.
    exact: Option<usize>,
    deadline: f64,
}

/// The vault's bindings plus the sequence waiting for its next chord.
pub struct Hotkeys {
    bindings: Keybindings,
    platform: Platform,
    pending: Option<Pending>,
}

impl Hotkeys {
    pub fn new(bindings: Keybindings) -> Self {
        Self {
            bindings,
            platform: Platform::current(),
            pending: None,
        }
    }

    /// The vault's bindings, with `Mod` still symbolic.
    pub fn bindings(&self) -> &Keybindings {
        &self.bindings
    }

    /// Which platform `Mod` means here.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Replaces the bindings, as loading a vault's settings does.
    pub fn set_bindings(&mut self, bindings: Keybindings) {
        self.bindings = bindings;
        self.pending = None;
    }

    /// Whether a sequence has started and waits for its next chord.
    #[cfg(test)]
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// When the started sequence times out, on the poll clock.
    pub fn deadline(&self) -> Option<f64> {
        self.pending.as_ref().map(|pending| pending.deadline)
    }

    /// Forgets a started sequence. Returns whether there was one.
    pub fn clear(&mut self) -> bool {
        self.pending.take().is_some()
    }

    /// Feeds one chord press, `now` as poll time in seconds.
    ///
    /// An auto-repeat neither starts nor extends a sequence, and runs a command only when the
    /// command opts into repeats: holding a hotkey must not close a tab per repeat.
    pub fn press(&mut self, chord: Chord, now: f64, commands: &[Command], repeat: bool) -> Press {
        let platform = self.platform;
        if repeat {
            if self.pending.is_some() {
                return Press::Pending;
            }
            let run = commands.iter().enumerate().find_map(|(index, command)| {
                if !command.repeatable {
                    return None;
                }
                let bound = self.bindings.bindings_for(command.id).iter().any(|sequence| {
                    matches!(sequence.chords(), [only] if only.matches(&chord, platform))
                });
                bound.then_some(index)
            });
            return run.map_or(Press::Ignored, Press::Run);
        }
        let mut chords = self
            .pending
            .take()
            .map_or_else(Vec::new, |pending| pending.chords);
        let waiting = !chords.is_empty();
        chords.push(chord);

        let mut exact = None;
        let mut longer = false;
        for (index, command) in commands.iter().enumerate() {
            for sequence in self.bindings.bindings_for(command.id) {
                let bound = sequence.chords();
                if bound.len() < chords.len() {
                    continue;
                }
                if !bound[..chords.len()]
                    .iter()
                    .zip(&chords)
                    .all(|(bound, pressed)| bound.matches(pressed, platform))
                {
                    continue;
                }
                if bound.len() == chords.len() {
                    exact.get_or_insert(index);
                } else {
                    longer = true;
                }
            }
        }

        if longer {
            self.pending = Some(Pending {
                chords,
                exact,
                deadline: now + CHORD_TIMEOUT,
            });
            return Press::Pending;
        }
        if let Some(index) = exact {
            return Press::Run(index);
        }
        if waiting {
            Press::Dropped
        } else {
            Press::Ignored
        }
    }

    /// Advances the clock. Returns the command to run when a started sequence times out with a
    /// binding for the chords already pressed, or `None`.
    pub fn tick(&mut self, now: f64) -> Option<usize> {
        let pending = self.pending.as_ref()?;
        if now < pending.deadline {
            return None;
        }
        self.pending.take().and_then(|pending| pending.exact)
    }
}
