//! Diagnostics: what a loader ignored, and the value-plus-warnings result it returns.
//!
//! Unknown keys stay in the file and are reported as warnings, so a settings file written by a
//! newer version still opens. Invalid values fall back to the default, so one typo never makes a
//! vault unusable.

use std::fmt;

/// What a [`Warning`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WarningKind {
    /// The key is not part of the format. It is ignored on load and left in the file.
    UnknownKey,
    /// The value could not be read; the default, or the theme's base value, is in effect.
    InvalidValue,
    /// Two commands answer to the same hotkey.
    Conflict,
}

/// Something a loader ignored instead of failing.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Warning {
    /// What went wrong.
    pub kind: WarningKind,
    /// Dotted key path, or the hotkey sequence for a conflict.
    pub key: String,
    /// A detail sentence that depends on the kind.
    pub detail: String,
}

impl Warning {
    /// A warning about one key.
    pub fn new(kind: WarningKind, key: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            kind,
            key: key.into(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            WarningKind::UnknownKey => write!(f, "unknown key `{}`", self.key),
            WarningKind::InvalidValue => {
                write!(f, "invalid value for `{}`: {}", self.key, self.detail)
            }
            WarningKind::Conflict => {
                write!(f, "conflicting hotkey `{}`: {}", self.key, self.detail)
            }
        }
    }
}

/// A parsed value and the warnings produced while reading it.
///
/// A file with no warnings loads exactly as written. Callers that show diagnostics, such as the
/// settings screen, can display each [`Warning`]; the app itself only needs [`Self::value`].
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded<T> {
    /// The settings that were read, with defaults for every missing or invalid key.
    pub value: T,
    /// Everything the loader ignored, sorted by key.
    pub warnings: Vec<Warning>,
}

impl<T> Loaded<T> {
    /// A value read without warnings, such as the defaults of a missing file.
    pub fn new(value: T) -> Self {
        Self {
            value,
            warnings: Vec::new(),
        }
    }

    /// Whether anything was ignored.
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }
}

/// Warnings collected while reading one file.
#[derive(Debug, Default)]
pub(crate) struct Warnings {
    items: Vec<Warning>,
}

impl Warnings {
    pub(crate) fn add(&mut self, warning: Warning) {
        self.items.push(warning);
    }

    pub(crate) fn unknown(&mut self, key: impl Into<String>) {
        self.add(Warning {
            kind: WarningKind::UnknownKey,
            key: key.into(),
            detail: String::new(),
        });
    }

    pub(crate) fn invalid(&mut self, key: impl Into<String>, detail: impl Into<String>) {
        self.add(Warning {
            kind: WarningKind::InvalidValue,
            key: key.into(),
            detail: detail.into(),
        });
    }

    /// Sorts by key so the order of the file never changes the order of the diagnostics.
    pub(crate) fn finish(mut self) -> Vec<Warning> {
        self.items
            .sort_by(|a, b| a.key.cmp(&b.key).then(a.kind.cmp(&b.kind)));
        self.items
    }
}
