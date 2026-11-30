//! Hotkeys: command ids mapped to one or more hotkeys, chords parsed into modifiers and a key,
//! and the default map that mirrors Obsidian's shortcuts.
//!
//! A chord is one key press such as `Ctrl+K`. A hotkey is a sequence of chords such as
//! `Ctrl+K Ctrl+T`. `Mod` is the platform's primary modifier: Command on macOS, Control
//! elsewhere. Chords are normalized when they are parsed, so two ways of writing the same press
//! compare equal and conflicts are detected on what the keyboard actually sends.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use serde::ser::{SerializeMap, Serializer};
use toml::{Table, Value};

use crate::reader;
use crate::warn::{Warning, WarningKind, Warnings};

/// The command ids the default hotkeys bind, named as Obsidian names them.
pub mod commands {
    /// Jump to a note by name.
    pub const QUICK_SWITCHER: &str = "switcher:open";
    /// Run any command.
    pub const COMMAND_PALETTE: &str = "command-palette:open";
    /// Create a note.
    pub const NEW_NOTE: &str = "file-explorer:new-file";
    /// Toggle between editing and reading view.
    pub const TOGGLE_READING_VIEW: &str = "markdown:toggle-preview";
    /// Search the vault.
    pub const SEARCH: &str = "global-search:open";
    /// Close the active tab.
    pub const CLOSE_TAB: &str = "workspace:close";
    /// Move to the next tab.
    pub const NEXT_TAB: &str = "workspace:next-tab";
    /// Go back to the previous note.
    pub const BACK: &str = "app:go-back";
    /// Go forward to the next note.
    pub const FORWARD: &str = "app:go-forward";
    /// Open a split to the right.
    pub const SPLIT_RIGHT: &str = "workspace:split-vertical";
    /// Open the settings.
    pub const SETTINGS: &str = "app:open-settings";
}

/// Which platform's primary modifier `Mod` means.
///
/// Parsing uses [`Platform::current`] by default. [`Chord::parse_with`] exists so a caller that
/// knows better, such as Margen Web reading the browser's OS, can be explicit, and so the tests
/// can cover both platforms on one machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    /// `Mod` is Command.
    MacOs,
    /// `Mod` is Control.
    Other,
}

impl Platform {
    /// The platform this build runs on.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }
}

/// The modifier keys held for one chord.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Modifiers {
    pub control: bool,
    pub command: bool,
    pub alt: bool,
    pub shift: bool,
}

/// A key on the keyboard, named the way a hotkey writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    /// A character key: a letter, a digit or punctuation. Letters are stored lowercase.
    Character(char),
    Tab,
    Enter,
    Escape,
    Space,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    /// A function key from `F1` to `F24`.
    Function(u8),
}

impl Key {
    fn parse(token: &str) -> Option<Self> {
        let lower = token.to_ascii_lowercase();
        let named = match lower.as_str() {
            "tab" => Some(Self::Tab),
            "enter" | "return" => Some(Self::Enter),
            "esc" | "escape" => Some(Self::Escape),
            "space" => Some(Self::Space),
            "backspace" => Some(Self::Backspace),
            "delete" | "del" => Some(Self::Delete),
            "insert" | "ins" => Some(Self::Insert),
            "home" => Some(Self::Home),
            "end" => Some(Self::End),
            "pageup" | "pgup" => Some(Self::PageUp),
            "pagedown" | "pgdn" | "pagedn" => Some(Self::PageDown),
            "up" | "arrowup" => Some(Self::ArrowUp),
            "down" | "arrowdown" => Some(Self::ArrowDown),
            "left" | "arrowleft" => Some(Self::ArrowLeft),
            "right" | "arrowright" => Some(Self::ArrowRight),
            _ => None,
        };
        if named.is_some() {
            return named;
        }
        if let Some(number) = lower.strip_prefix('f')
            && let Ok(number) = number.parse::<u8>()
            && (1..=24).contains(&number)
        {
            return Some(Self::Function(number));
        }
        let mut characters = token.chars();
        match (characters.next(), characters.next()) {
            (Some(character), None) => Some(Self::Character(character.to_ascii_lowercase())),
            _ => None,
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Character(character) if character.is_ascii_alphabetic() => {
                write!(f, "{}", character.to_ascii_uppercase())
            }
            Self::Character(character) => write!(f, "{character}"),
            Self::Tab => f.write_str("Tab"),
            Self::Enter => f.write_str("Enter"),
            Self::Escape => f.write_str("Escape"),
            Self::Space => f.write_str("Space"),
            Self::Backspace => f.write_str("Backspace"),
            Self::Delete => f.write_str("Delete"),
            Self::Insert => f.write_str("Insert"),
            Self::Home => f.write_str("Home"),
            Self::End => f.write_str("End"),
            Self::PageUp => f.write_str("PageUp"),
            Self::PageDown => f.write_str("PageDown"),
            Self::ArrowUp => f.write_str("Up"),
            Self::ArrowDown => f.write_str("Down"),
            Self::ArrowLeft => f.write_str("Left"),
            Self::ArrowRight => f.write_str("Right"),
            Self::Function(number) => write!(f, "F{number}"),
        }
    }
}

/// One key press: the modifiers held and the key itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chord {
    modifiers: Modifiers,
    key: Key,
}

impl Chord {
    /// A chord from its parts, for a view that turns a key event into a binding.
    pub fn new(key: Key, modifiers: Modifiers) -> Self {
        Self { modifiers, key }
    }

    /// Parses a chord for the current platform, so `Mod` follows the host.
    pub fn parse(input: &str) -> std::result::Result<Self, ChordError> {
        Self::parse_with(input, Platform::current())
    }

    /// Parses a chord, resolving `Mod` for `platform`.
    pub fn parse_with(input: &str, platform: Platform) -> std::result::Result<Self, ChordError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(ChordError::Empty);
        }
        // A plus key is written as a trailing `+`, which would otherwise split into an empty
        // token: `Ctrl++` is Control and plus.
        let (modifier_text, key) = if input == "+" {
            ("", "+")
        } else if let Some(prefix) = input.strip_suffix("++") {
            (prefix, "+")
        } else {
            input.rsplit_once('+').unwrap_or(("", input))
        };
        if key.is_empty() {
            return Err(ChordError::MissingKey);
        }
        Ok(Self {
            modifiers: parse_modifiers(modifier_text, platform)?,
            key: Key::parse(key).ok_or_else(|| ChordError::UnknownToken(key.to_owned()))?,
        })
    }

    /// The key that is pressed.
    pub fn key(&self) -> Key {
        self.key
    }

    /// The modifiers held with it.
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }
}

fn parse_modifiers(input: &str, platform: Platform) -> std::result::Result<Modifiers, ChordError> {
    let mut modifiers = Modifiers::default();
    if input.is_empty() {
        return Ok(modifiers);
    }
    for token in input.split('+') {
        if token.is_empty() {
            return Err(ChordError::EmptyToken);
        }
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers.control = true,
            "cmd" | "command" | "super" | "meta" | "win" | "windows" => {
                modifiers.command = true;
            }
            "mod" => match platform {
                Platform::MacOs => modifiers.command = true,
                Platform::Other => modifiers.control = true,
            },
            "alt" | "option" | "opt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            _ => return Err(ChordError::UnknownToken(token.to_owned())),
        }
    }
    Ok(modifiers)
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let named = [
            (self.modifiers.control, "Ctrl"),
            (self.modifiers.command, "Cmd"),
            (self.modifiers.alt, "Alt"),
            (self.modifiers.shift, "Shift"),
        ];
        let mut first = true;
        for (pressed, name) in named {
            if pressed {
                if !first {
                    f.write_str("+")?;
                }
                f.write_str(name)?;
                first = false;
            }
        }
        if !first {
            f.write_str("+")?;
        }
        write!(f, "{}", self.key)
    }
}

impl FromStr for Chord {
    type Err = ChordError;

    fn from_str(input: &str) -> std::result::Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// Text that is not a hotkey.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChordError {
    /// No chord was given.
    Empty,
    /// An empty token between separators, as in `Ctrl++K`.
    EmptyToken,
    /// Modifiers with no key, as in `Ctrl+`.
    MissingKey,
    /// A token that is neither a modifier nor a known key.
    UnknownToken(String),
}

impl fmt::Display for ChordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a hotkey cannot be empty"),
            Self::EmptyToken => f.write_str("a hotkey cannot have an empty modifier"),
            Self::MissingKey => f.write_str("a hotkey needs a key after its modifiers"),
            Self::UnknownToken(token) => {
                write!(f, "unknown key or modifier `{token}`")
            }
        }
    }
}

impl std::error::Error for ChordError {}

/// One hotkey: a sequence of one or more chords pressed in order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeySequence {
    chords: Vec<Chord>,
}

impl KeySequence {
    /// Parses a hotkey for the current platform, so `Mod` follows the host.
    pub fn parse(input: &str) -> std::result::Result<Self, ChordError> {
        Self::parse_with(input, Platform::current())
    }

    /// Parses a hotkey, resolving `Mod` for `platform`.
    ///
    /// Chords are separated by whitespace, as in `Ctrl+K Ctrl+T`.
    pub fn parse_with(input: &str, platform: Platform) -> std::result::Result<Self, ChordError> {
        let mut chords = Vec::new();
        for token in input.split_whitespace() {
            chords.push(Chord::parse_with(token, platform)?);
        }
        if chords.is_empty() {
            return Err(ChordError::Empty);
        }
        Ok(Self { chords })
    }

    /// The chords pressed in order.
    pub fn chords(&self) -> &[Chord] {
        &self.chords
    }
}

impl fmt::Display for KeySequence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, chord) in self.chords.iter().enumerate() {
            if index > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{chord}")?;
        }
        Ok(())
    }
}

impl FromStr for KeySequence {
    type Err = ChordError;

    fn from_str(input: &str) -> std::result::Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// Commands and the hotkeys that run them.
///
/// A command maps to every hotkey the user assigned, and each hotkey may be a chord sequence.
/// A command with no hotkeys is still listed so that unbinding a default survives a round trip
/// and can be written back as an empty array.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keybindings {
    bindings: BTreeMap<String, Vec<KeySequence>>,
}

impl Keybindings {
    /// An empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// The default map: Obsidian's shortcuts, with `Mod` so macOS gets Command.
    pub fn defaults() -> Self {
        let mut bindings = Self::new();
        for (command, hotkeys) in DEFAULT_HOTKEYS {
            let sequences = hotkeys
                .iter()
                .map(|hotkey| KeySequence::parse(hotkey).expect("the default hotkeys are valid"))
                .collect();
            bindings.bindings.insert((*command).to_owned(), sequences);
        }
        bindings
    }

    /// The hotkeys assigned to one command, in the order the file lists them.
    pub fn bindings_for(&self, command: &str) -> &[KeySequence] {
        self.bindings.get(command).map_or(&[], Vec::as_slice)
    }

    /// Replaces every hotkey of one command. An empty list unbinds it.
    pub fn bind(&mut self, command: impl Into<String>, sequences: Vec<KeySequence>) {
        self.bindings.insert(command.into(), sequences);
    }

    /// Removes a command and its hotkeys.
    pub fn unbind(&mut self, command: &str) -> Option<Vec<KeySequence>> {
        self.bindings.remove(command)
    }

    /// Every command and its hotkeys, sorted by command id.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[KeySequence])> {
        self.bindings
            .iter()
            .map(|(command, sequences)| (command.as_str(), sequences.as_slice()))
    }

    /// How many commands the map mentions, bound or not.
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// Whether no command is mentioned.
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// Every hotkey claimed by more than one command.
    ///
    /// A command that lists the same hotkey twice is not a conflict with itself.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut owners: BTreeMap<&KeySequence, BTreeSet<&str>> = BTreeMap::new();
        for (command, sequences) in &self.bindings {
            for sequence in sequences {
                owners.entry(sequence).or_default().insert(command);
            }
        }
        owners
            .into_iter()
            .filter(|(_, commands)| commands.len() > 1)
            .map(|(sequence, commands)| Conflict {
                sequence: sequence.clone(),
                commands: commands.into_iter().map(str::to_owned).collect(),
            })
            .collect()
    }

    /// Replaces the commands in `self` with the commands in `other`.
    pub(crate) fn overlay(&mut self, other: Self) {
        for (command, sequences) in other.bindings {
            self.bindings.insert(command, sequences);
        }
    }

    /// Reads the `[hotkeys]` table. Command ids are free-form keys, so nothing inside it is
    /// unknown; only malformed hotkeys are reported.
    pub(crate) fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let mut table = reader::table(warnings, "", root, "hotkeys");
        let mut bindings = Self::new();
        for (command, value) in std::mem::take(&mut table) {
            match read_hotkeys(&value) {
                Ok(sequences) => {
                    bindings.bindings.insert(command, sequences);
                }
                Err(detail) => warnings.invalid(
                    reader::path("hotkeys", &command),
                    format!("{detail}; keeping the default binding"),
                ),
            }
        }
        bindings
    }
}

fn read_hotkeys(value: &Value) -> std::result::Result<Vec<KeySequence>, String> {
    match value {
        Value::String(text) => parse_hotkey(text).map(|sequence| vec![sequence]),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => parse_hotkey(text),
                other => Err(format!(
                    "expected hotkey strings, found {}",
                    other.type_str()
                )),
            })
            .collect(),
        other => Err(format!(
            "expected a hotkey string or an array of them, found {}",
            other.type_str()
        )),
    }
}

fn parse_hotkey(text: &str) -> std::result::Result<KeySequence, String> {
    KeySequence::parse(text).map_err(|error| format!("`{text}` is not a hotkey: {error}"))
}

impl serde::Serialize for Keybindings {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.bindings.len()))?;
        for (command, sequences) in &self.bindings {
            match sequences.as_slice() {
                [sequence] => map.serialize_entry(command, &sequence.to_string())?,
                many => map.serialize_entry(
                    command,
                    &many.iter().map(ToString::to_string).collect::<Vec<_>>(),
                )?,
            }
        }
        map.end()
    }
}

/// One hotkey claimed by more than one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The hotkey that is claimed twice.
    pub sequence: KeySequence,
    /// The commands that claim it, sorted by id.
    pub commands: Vec<String>,
}

impl Conflict {
    /// The warning this conflict produces, for the settings screen.
    pub fn warning(&self) -> Warning {
        let command_list = self
            .commands
            .iter()
            .map(|command| format!("`{command}`"))
            .collect::<Vec<_>>()
            .join(", ");
        Warning::new(
            WarningKind::Conflict,
            self.sequence.to_string(),
            format!("bound to {command_list}"),
        )
    }
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let command_list = self
            .commands
            .iter()
            .map(|command| format!("`{command}`"))
            .collect::<Vec<_>>()
            .join(", ");
        write!(f, "`{}` is bound to {command_list}", self.sequence)
    }
}

/// The default hotkeys, written with `Mod` so the same table works on every platform.
const DEFAULT_HOTKEYS: &[(&str, &[&str])] = &[
    (commands::QUICK_SWITCHER, &["Mod+O"]),
    (commands::COMMAND_PALETTE, &["Mod+P"]),
    (commands::NEW_NOTE, &["Mod+N"]),
    (commands::TOGGLE_READING_VIEW, &["Mod+E"]),
    (commands::SEARCH, &["Mod+Shift+F"]),
    (commands::CLOSE_TAB, &["Mod+W"]),
    (commands::NEXT_TAB, &["Ctrl+Tab"]),
    (commands::BACK, &["Alt+Left"]),
    (commands::FORWARD, &["Alt+Right"]),
    (commands::SPLIT_RIGHT, &["Mod+\\"]),
    (commands::SETTINGS, &["Mod+,"]),
];
