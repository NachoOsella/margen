//! Hotkeys: command ids mapped to one or more hotkeys, chords parsed into modifiers and a key,
//! and the default map that mirrors Obsidian's shortcuts.
//!
//! A chord is one key press such as `Ctrl+K`. A hotkey is a sequence of chords such as
//! `Ctrl+K Ctrl+T`. `Mod` is the platform's primary modifier, Command on macOS and Control
//! elsewhere, and it stays symbolic: settings files store `Mod+O`, and the platform resolves it
//! only when a key is matched or two bindings are checked for conflicts. A vault that syncs
//! between a Linux laptop and a Mac therefore keeps its shortcuts, and Margen Web can pass the
//! browser's platform explicitly.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::ser::{SerializeMap, Serializer};
use toml::{Table, Value};

use crate::reader;
use crate::warn::{Warning, WarningKind, Warnings};

/// The command ids the default hotkeys bind, named as Obsidian names them.
pub mod commands {
    /// Toggle Vim mode. Unbound by default.
    pub const TOGGLE_VIM: &str = "editor:toggle-vim";
    pub const OPEN_AI: &str = "ai:open";
    pub const AI_SUGGEST_FLASHCARDS: &str = "ai:suggest-flashcards";
    pub const AI_FOLDER_FLASHCARDS: &str = "ai:folder-flashcards";
    /// Open the inline AI bar at the editor cursor or selection.
    pub const AI_INLINE: &str = "ai:inline";
    /// Start a new AI conversation.
    pub const AI_NEW_CHAT: &str = "ai:new-chat";
    /// Switch the AI panel between Ask and Agent.
    pub const AI_TOGGLE_MODE: &str = "ai:toggle-mode";
    /// Jump to a note by name.
    pub const QUICK_SWITCHER: &str = "switcher:open";
    /// Run any command.
    pub const COMMAND_PALETTE: &str = "command-palette:open";
    /// Create a note.
    pub const NEW_NOTE: &str = "file-explorer:new-file";
    /// Create a folder.
    pub const NEW_FOLDER: &str = "file-explorer:new-folder";
    /// Rename the focused note or folder, rewriting the links that point at it.
    pub const RENAME: &str = "file-explorer:rename";
    /// Move the focused note or folder to the vault's trash.
    pub const DELETE: &str = "file-explorer:delete";
    /// Open today's note, creating it from the configured template.
    pub const OPEN_DAILY_NOTE: &str = "daily-notes:open-today";
    /// Toggle between editing and reading view.
    pub const TOGGLE_READING_VIEW: &str = "markdown:toggle-preview";
    /// Show or hide the left sidebar.
    pub const TOGGLE_LEFT_SIDEBAR: &str = "app:toggle-left-sidebar";
    /// Show or hide the right sidebar.
    pub const TOGGLE_RIGHT_SIDEBAR: &str = "app:toggle-right-sidebar";
    /// Search the vault.
    pub const SEARCH: &str = "global-search:open";
    /// Open a new tab.
    pub const NEW_TAB: &str = "workspace:new-tab";
    /// Close the active tab.
    pub const CLOSE_TAB: &str = "workspace:close";
    /// Move to the next tab.
    pub const NEXT_TAB: &str = "workspace:next-tab";
    /// Move to the previous tab.
    pub const PREVIOUS_TAB: &str = "workspace:previous-tab";
    /// Go back to the previous note.
    pub const BACK: &str = "app:go-back";
    /// Go forward to the next note.
    pub const FORWARD: &str = "app:go-forward";
    /// Open a split to the right. Obsidian has no default hotkey for it.
    pub const SPLIT_RIGHT: &str = "workspace:split-vertical";
    /// Open the settings.
    pub const SETTINGS: &str = "app:open-settings";
    /// Open the GitHub sync panel. Obsidian has no default hotkey for it.
    pub const SYNC: &str = "sync:open";
    /// Open the graph view.
    pub const OPEN_GRAPH: &str = "graph:open";
    /// Find text in the open note.
    pub const FIND: &str = "editor:find";
    /// Find and replace text in the open note.
    pub const REPLACE: &str = "editor:replace";
    /// Make the whole interface larger.
    pub const ZOOM_IN: &str = "window:zoom-in";
    /// Make the whole interface smaller.
    pub const ZOOM_OUT: &str = "window:zoom-out";
    /// Return the interface to its default size.
    pub const RESET_ZOOM: &str = "window:reset-zoom";
}

/// Which platform's primary modifier `Mod` means.
///
/// A native app passes [`Platform::current`]; `wasm32` builds cannot know the browser's operating
/// system at compile time, so Margen Web passes `MacOs` or `Other` from the platform adapter.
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
    /// The symbolic `Mod`. It is resolved with [`Self::resolved`] at match or conflict time, so
    /// it can be written back to a file unchanged.
    pub primary: bool,
    pub control: bool,
    pub command: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Modifiers {
    /// Resolves `Mod` for `platform`, leaving every other modifier as written.
    pub fn resolved(&self, platform: Platform) -> Self {
        let mut resolved = *self;
        if resolved.primary {
            resolved.primary = false;
            match platform {
                Platform::MacOs => resolved.command = true,
                Platform::Other => resolved.control = true,
            }
        }
        resolved
    }
}

/// A key on the keyboard, named the way a hotkey writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    /// A character key: a letter, a digit or punctuation.
    ///
    /// Build one with [`Key::character`] so its case fold matches a parsed hotkey.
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

fn single_lowercase(character: char) -> Option<char> {
    let mut lower = character.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => Some(single),
        _ => None,
    }
}

fn single_uppercase(character: char) -> Option<char> {
    let mut upper = character.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(single), None) => Some(single),
        _ => None,
    }
}

/// Folds a character to lowercase only when the fold survives a display round trip.
///
/// For example `K` becomes `k`, but `ı` (dotless i) keeps its form: it uppercases to `I`, which
/// lowercases to `i`, so folding would make the saved hotkey and the parsed one disagree.
fn fold_character(character: char) -> char {
    let Some(lower) = single_lowercase(character) else {
        return character;
    };
    let Some(upper) = single_uppercase(lower) else {
        return character;
    };
    if single_lowercase(upper) == Some(lower) {
        lower
    } else {
        character
    }
}

/// The character printed for a key, chosen so that parsing the output gives the key back.
fn display_character(character: char) -> char {
    match single_uppercase(character) {
        Some(upper) if Key::character(upper) == Key::Character(character) => upper,
        _ => character,
    }
}

impl Key {
    /// A character key, folded to lowercase only when the fold displays back unchanged.
    ///
    /// A parsed hotkey stores `k` for `K`. Build keys that come from a platform event with this
    /// function, or pass them to [`Chord::new`], so they compare equal to the parsed binding.
    pub fn character(character: char) -> Self {
        Self::Character(fold_character(character))
    }

    fn normalized(self) -> Self {
        match self {
            Self::Character(character) => Self::character(character),
            other => other,
        }
    }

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
            (Some(character), None) => Some(Self::character(character)),
            _ => None,
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Character(character) => write!(f, "{}", display_character(*character)),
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
///
/// The chord keeps `Mod` as written. Compare chords with [`Self::matches`], which resolves
/// `Mod` for one platform, rather than with `==`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chord {
    modifiers: Modifiers,
    key: Key,
}

impl Chord {
    /// A chord from its parts, normalizing the key the same way parsing does.
    ///
    /// A view that turns a key event into a binding passes `Key::Character('K')` here and gets
    /// the same chord as `Ctrl+K` from a file.
    pub fn new(key: Key, modifiers: Modifiers) -> Self {
        Self {
            modifiers,
            key: key.normalized(),
        }
    }

    /// Parses a chord exactly as written. `Mod` stays symbolic.
    pub fn parse(input: &str) -> std::result::Result<Self, ChordError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(ChordError::Empty);
        }
        if input.chars().any(char::is_control) {
            return Err(ChordError::ControlCharacter);
        }
        // A plus key is written as a trailing `+`, which would otherwise split into an empty
        // token: `Ctrl++` is Control and plus.
        let (modifier_text, key_text) = if input == "+" {
            ("", "+")
        } else if let Some(prefix) = input.strip_suffix("++") {
            if prefix.is_empty() {
                return Err(ChordError::EmptyToken);
            }
            (prefix, "+")
        } else {
            input.rsplit_once('+').unwrap_or(("", input))
        };
        if key_text.is_empty() {
            return Err(ChordError::MissingKey);
        }
        // A separator with nothing in front of it, as in `+K`, is an empty modifier, not a key.
        if modifier_text.is_empty() && input != key_text {
            return Err(ChordError::EmptyToken);
        }
        Ok(Self::new(
            Key::parse(key_text).ok_or_else(|| ChordError::UnknownToken(key_text.to_owned()))?,
            parse_modifiers(modifier_text)?,
        ))
    }

    /// The key that is pressed.
    pub fn key(&self) -> Key {
        self.key
    }

    /// The modifiers held with it, with `Mod` still symbolic.
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    /// The chord with `Mod` resolved for `platform`. The stored chord is unchanged.
    pub fn resolved(&self, platform: Platform) -> Self {
        Self {
            modifiers: self.modifiers.resolved(platform),
            key: self.key,
        }
    }

    /// Whether both chords are the same press on `platform`.
    ///
    /// `Mod+K` matches `Ctrl+K` on Linux and Windows and `Cmd+K` on macOS.
    pub fn matches(&self, other: &Self, platform: Platform) -> bool {
        self.resolved(platform) == other.resolved(platform)
    }
}

fn parse_modifiers(input: &str) -> std::result::Result<Modifiers, ChordError> {
    let mut modifiers = Modifiers::default();
    if input.is_empty() {
        return Ok(modifiers);
    }
    for token in input.split('+') {
        if token.is_empty() {
            return Err(ChordError::EmptyToken);
        }
        match token.to_ascii_lowercase().as_str() {
            "mod" => modifiers.primary = true,
            "ctrl" | "control" => modifiers.control = true,
            "cmd" | "command" | "super" | "meta" | "win" | "windows" => {
                modifiers.command = true;
            }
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
            (self.modifiers.primary, "Mod"),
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
    /// An empty modifier token, as in `+K`, `++` or `Ctrl++K`.
    EmptyToken,
    /// Modifiers with no key, as in `Ctrl+`.
    MissingKey,
    /// A control character such as a tab or a null byte.
    ControlCharacter,
    /// A token that is neither a modifier nor a known key.
    UnknownToken(String),
}

impl fmt::Display for ChordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a hotkey cannot be empty"),
            Self::EmptyToken => f.write_str("a hotkey cannot have an empty modifier"),
            Self::MissingKey => f.write_str("a hotkey needs a key after its modifiers"),
            Self::ControlCharacter => f.write_str("a hotkey cannot contain control characters"),
            Self::UnknownToken(token) => write!(f, "unknown key or modifier `{token}`"),
        }
    }
}

impl std::error::Error for ChordError {}

/// One hotkey: a sequence of one or more chords pressed in order.
///
/// Like [`Chord`], a sequence keeps `Mod` symbolic. Use [`Self::matches`] to compare two hotkeys
/// for one platform.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeySequence {
    chords: Vec<Chord>,
}

impl KeySequence {
    /// A hotkey from its chords, or `None` when the list is empty.
    pub fn new(chords: Vec<Chord>) -> Option<Self> {
        if chords.is_empty() {
            None
        } else {
            Some(Self { chords })
        }
    }

    /// Parses a hotkey exactly as written. Chords are separated by spaces, as in
    /// `Ctrl+K Ctrl+T`, and `Mod` stays symbolic.
    pub fn parse(input: &str) -> std::result::Result<Self, ChordError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(ChordError::Empty);
        }
        if input.chars().any(char::is_control) {
            return Err(ChordError::ControlCharacter);
        }
        let mut chords = Vec::new();
        for token in input.split_whitespace() {
            chords.push(Chord::parse(token)?);
        }
        Ok(Self { chords })
    }

    /// The chords pressed in order.
    pub fn chords(&self) -> &[Chord] {
        &self.chords
    }

    /// The sequence with `Mod` resolved for `platform`. The stored sequence is unchanged.
    pub fn resolved(&self, platform: Platform) -> Self {
        Self {
            chords: self
                .chords
                .iter()
                .map(|chord| chord.resolved(platform))
                .collect(),
        }
    }

    /// Whether both hotkeys are the same presses on `platform`.
    pub fn matches(&self, other: &Self, platform: Platform) -> bool {
        self.chords.len() == other.chords.len()
            && self
                .chords
                .iter()
                .zip(&other.chords)
                .all(|(chord, other)| chord.matches(other, platform))
    }

    /// Whether this hotkey begins with every chord of `prefix` on `platform`.
    ///
    /// A command bound to `Ctrl+K` and one bound to `Ctrl+K Ctrl+T` share the start.
    pub fn starts_with(&self, prefix: &Self, platform: Platform) -> bool {
        self.chords.len() >= prefix.chords.len()
            && self.chords[..prefix.chords.len()]
                .iter()
                .zip(&prefix.chords)
                .all(|(chord, prefix)| chord.matches(prefix, platform))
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
/// and can be written back as an empty array. Bindings keep `Mod` symbolic; only matching and
/// conflict detection resolve it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keybindings {
    bindings: BTreeMap<String, Vec<KeySequence>>,
}

/// A named set of hotkeys a new vault can start from.
///
/// [`Keybindings::for_preset`] builds the whole map, so a caller picks one and edits from there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyPreset {
    /// Obsidian's shortcuts, the default map.
    Obsidian,
    /// VS Code's ergonomic shortcuts.
    VsCode,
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

    /// The hotkeys of `preset`. Both presets are conflict-free on every platform.
    pub fn for_preset(preset: HotkeyPreset) -> Self {
        let mut bindings = Self::defaults();
        if preset == HotkeyPreset::VsCode {
            for (command, hotkeys) in VS_CODE_HOTKEYS {
                let sequences = hotkeys
                    .iter()
                    .map(|hotkey| KeySequence::parse(hotkey).expect("the preset hotkeys are valid"))
                    .collect();
                bindings.bindings.insert((*command).to_owned(), sequences);
            }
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

    /// Every pair of commands whose hotkeys overlap on `platform`.
    ///
    /// Two hotkeys conflict when they are the same presses, or when the shorter one is a strict
    /// prefix of the longer one: on `Ctrl+K` the app cannot know whether the user is about to
    /// finish `Ctrl+K Ctrl+T`. Hotkeys that only share a first chord and then differ do not
    /// conflict. Each pair is reported once.
    pub fn conflicts(&self, platform: Platform) -> Vec<Conflict> {
        let entries: Vec<(&str, KeySequence)> = self
            .bindings
            .iter()
            .flat_map(|(command, sequences)| {
                sequences
                    .iter()
                    .map(move |sequence| (command.as_str(), sequence.resolved(platform)))
            })
            .collect();
        let mut conflicts = Vec::new();
        for (index, (command, sequence)) in entries.iter().enumerate() {
            for (other, other_sequence) in &entries[index + 1..] {
                if command == other {
                    continue;
                }
                if sequence == other_sequence {
                    let (first, second) = if command <= other {
                        (*command, *other)
                    } else {
                        (*other, *command)
                    };
                    conflicts.push(Conflict {
                        sequence: sequence.clone(),
                        command: first.to_owned(),
                        other: second.to_owned(),
                        longer: None,
                    });
                } else if sequence.starts_with(other_sequence, platform) {
                    conflicts.push(Conflict {
                        sequence: other_sequence.clone(),
                        command: (*other).to_owned(),
                        other: (*command).to_owned(),
                        longer: Some(sequence.clone()),
                    });
                } else if other_sequence.starts_with(sequence, platform) {
                    conflicts.push(Conflict {
                        sequence: sequence.clone(),
                        command: (*command).to_owned(),
                        other: (*other).to_owned(),
                        longer: Some(other_sequence.clone()),
                    });
                }
            }
        }
        conflicts.sort();
        conflicts.dedup();
        conflicts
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

/// Two commands whose hotkeys overlap on one platform.
///
/// The conflict is built from resolved hotkeys, so `sequence` reads `Ctrl+K` on Linux and
/// Windows and `Cmd+K` on macOS. It is a diagnostic, not a value to write back: files keep `Mod`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Conflict {
    /// The shorter hotkey both commands claim.
    pub sequence: KeySequence,
    /// The command bound to `sequence`.
    pub command: String,
    /// The other command, bound to `sequence` too or to a hotkey that starts with it.
    pub other: String,
    /// The other command's hotkey when it extends `sequence` instead of equalling it.
    pub longer: Option<KeySequence>,
}

impl Conflict {
    /// The warning this conflict produces, for the settings screen.
    pub fn warning(&self) -> Warning {
        let detail = match &self.longer {
            None => format!("bound to `{}` and `{}`", self.command, self.other),
            Some(longer) => format!(
                "`{}` binds it and `{}` binds `{longer}`, which starts the same way",
                self.command, self.other
            ),
        };
        Warning::new(WarningKind::Conflict, self.sequence.to_string(), detail)
    }
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.longer {
            None => write!(
                f,
                "`{}` is bound to `{}` and `{}`",
                self.sequence, self.command, self.other
            ),
            Some(longer) => write!(
                f,
                "`{}` is bound to `{}`, and `{}` binds `{longer}`",
                self.sequence, self.command, self.other
            ),
        }
    }
}

/// The default hotkeys, written with `Mod` so the same table works on every platform.
const DEFAULT_HOTKEYS: &[(&str, &[&str])] = &[
    (commands::QUICK_SWITCHER, &["Mod+O"]),
    (commands::COMMAND_PALETTE, &["Mod+P"]),
    (commands::NEW_NOTE, &["Mod+N"]),
    (commands::RENAME, &["F2"]),
    (commands::TOGGLE_READING_VIEW, &["Mod+E"]),
    (commands::SEARCH, &["Mod+Shift+F"]),
    (commands::NEW_TAB, &["Mod+T"]),
    (commands::CLOSE_TAB, &["Mod+W"]),
    (commands::NEXT_TAB, &["Ctrl+Tab"]),
    (commands::PREVIOUS_TAB, &["Ctrl+Shift+Tab"]),
    (commands::BACK, &["Mod+Alt+Left"]),
    (commands::FORWARD, &["Mod+Alt+Right"]),
    (commands::SETTINGS, &["Mod+,"]),
    (commands::OPEN_GRAPH, &["Mod+G"]),
    (commands::TOGGLE_RIGHT_SIDEBAR, &["Mod+Shift+B"]),
    (commands::FIND, &["Mod+F"]),
    (commands::REPLACE, &["Mod+H"]),
    (commands::ZOOM_IN, &["Mod+="]),
    (commands::ZOOM_OUT, &["Mod+-"]),
    (commands::RESET_ZOOM, &["Mod+0"]),
    (commands::OPEN_AI, &["Mod+Shift+A"]),
    (commands::AI_INLINE, &["Mod+K"]),
];

/// The VS Code preset. Every command the default map binds is overridden, so no key of the
/// Obsidian map survives that VS Code uses for something else.
const VS_CODE_HOTKEYS: &[(&str, &[&str])] = &[
    (commands::COMMAND_PALETTE, &["Mod+Shift+P"]),
    (commands::QUICK_SWITCHER, &["Mod+P"]),
    (commands::SEARCH, &["Mod+Shift+F"]),
    (commands::SPLIT_RIGHT, &["Mod+\\"]),
    (commands::TOGGLE_LEFT_SIDEBAR, &["Mod+B"]),
    (commands::TOGGLE_RIGHT_SIDEBAR, &["Mod+Alt+B"]),
    (commands::SETTINGS, &["Mod+,"]),
    (commands::NEW_NOTE, &["Mod+N"]),
    (commands::CLOSE_TAB, &["Mod+W"]),
    (commands::NEW_TAB, &["Mod+T"]),
    (commands::NEXT_TAB, &["Ctrl+Tab"]),
    (commands::PREVIOUS_TAB, &["Ctrl+Shift+Tab"]),
    (commands::FIND, &["Mod+F"]),
    (commands::REPLACE, &["Mod+H"]),
    (commands::TOGGLE_READING_VIEW, &["Mod+Shift+V"]),
    (commands::OPEN_GRAPH, &["Mod+Shift+G"]),
    (commands::BACK, &["Alt+ArrowLeft"]),
    (commands::FORWARD, &["Alt+ArrowRight"]),
    (commands::RENAME, &["F2"]),
    (commands::OPEN_DAILY_NOTE, &["Mod+Shift+D"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn sequence(hotkey: &str) -> KeySequence {
        KeySequence::parse(hotkey).expect("valid hotkey")
    }

    #[test]
    fn the_obsidian_preset_is_the_default_map() {
        assert_eq!(
            Keybindings::for_preset(HotkeyPreset::Obsidian),
            Keybindings::defaults()
        );
    }

    #[test]
    fn the_vs_code_preset_has_no_conflicts_on_any_platform() {
        let bindings = Keybindings::for_preset(HotkeyPreset::VsCode);
        for platform in [Platform::MacOs, Platform::Other] {
            assert_eq!(bindings.conflicts(platform), Vec::new(), "{platform:?}");
        }
    }

    #[test]
    fn the_vs_code_preset_binds_the_ergonomic_keys() {
        let bindings = Keybindings::for_preset(HotkeyPreset::VsCode);
        for (command, hotkey) in [
            (commands::COMMAND_PALETTE, "Mod+Shift+P"),
            (commands::QUICK_SWITCHER, "Mod+P"),
            (commands::SEARCH, "Mod+Shift+F"),
            (commands::SPLIT_RIGHT, "Mod+\\"),
            (commands::TOGGLE_LEFT_SIDEBAR, "Mod+B"),
            (commands::TOGGLE_RIGHT_SIDEBAR, "Mod+Alt+B"),
            (commands::SETTINGS, "Mod+,"),
            (commands::NEW_NOTE, "Mod+N"),
            (commands::CLOSE_TAB, "Mod+W"),
            (commands::NEW_TAB, "Mod+T"),
            (commands::NEXT_TAB, "Ctrl+Tab"),
            (commands::PREVIOUS_TAB, "Ctrl+Shift+Tab"),
            (commands::FIND, "Mod+F"),
            (commands::REPLACE, "Mod+H"),
            (commands::TOGGLE_READING_VIEW, "Mod+Shift+V"),
            (commands::OPEN_GRAPH, "Mod+Shift+G"),
            (commands::BACK, "Alt+ArrowLeft"),
            (commands::FORWARD, "Alt+ArrowRight"),
            (commands::RENAME, "F2"),
            (commands::OPEN_DAILY_NOTE, "Mod+Shift+D"),
        ] {
            assert_eq!(
                bindings.bindings_for(command),
                [sequence(hotkey)],
                "{command}"
            );
        }
        // `Mod` stays symbolic, so the same preset needs Command on macOS.
        assert_eq!(
            bindings.bindings_for(commands::SPLIT_RIGHT)[0].resolved(Platform::MacOs),
            sequence("Cmd+\\")
        );
    }

    #[test]
    fn both_presets_keep_the_hotkey_map_complete() {
        for preset in [HotkeyPreset::Obsidian, HotkeyPreset::VsCode] {
            let bindings = Keybindings::for_preset(preset);
            for (command, _) in DEFAULT_HOTKEYS {
                assert!(
                    !bindings.bindings_for(command).is_empty(),
                    "{preset:?} leaves {command} unbound"
                );
            }
        }
    }
}
