use std::fmt;

/// Result of reading or writing settings.
pub type Result<T> = std::result::Result<T, ConfigError>;

/// Something that stopped a settings file from being read or written.
///
/// A setting with the wrong type, an unknown key or a malformed hotkey never becomes a
/// `ConfigError`: those are [`Warning`](crate::Warning)s and the default stays in effect. Only
/// text that is not TOML, or an edit that cannot be applied, fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// The text is not valid TOML, so no setting could be read.
    Parse(String),
    /// A single-setting edit does not fit the document's structure.
    Edit(String),
    /// The settings could not be written back as TOML.
    Serialize(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(message) => write!(f, "invalid TOML: {message}"),
            Self::Edit(message) => write!(f, "cannot edit the settings: {message}"),
            Self::Serialize(message) => write!(f, "cannot write the settings: {message}"),
        }
    }
}

impl std::error::Error for ConfigError {}
