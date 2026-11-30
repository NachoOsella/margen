use std::fmt;

use crate::error::invalid_path;
use crate::{Result, TRASH_DIR, VaultError};

/// A normalized path relative to the vault root.
///
/// Separators are always `/`, whatever the platform uses. Redundant separators and `.`
/// segments are removed, so two strings naming the same note produce the same path.
///
/// Absolute paths are rejected, as are `..` segments, `\`, `:` and NUL. Rejecting `:` keeps
/// paths usable on Windows, where it is forbidden in file names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VaultPath(String);

impl VaultPath {
    /// Normalizes a vault-relative path.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::InvalidPath`] when `path` is empty, absolute, or contains `..`,
    /// `\`, `:` or NUL.
    pub fn new(path: &str) -> Result<Self> {
        if path.starts_with('/') {
            return Err(invalid_path(path, "paths are relative to the vault root"));
        }
        if path.contains('\0') {
            return Err(invalid_path(path, "paths cannot contain NUL"));
        }
        if path.contains('\\') {
            return Err(invalid_path(path, "use '/' as the separator"));
        }
        if path.contains(':') {
            return Err(invalid_path(path, "':' is not allowed in vault paths"));
        }

        let mut normalized = String::with_capacity(path.len());
        for segment in path.split('/') {
            match segment {
                "" | "." => {}
                ".." => return Err(invalid_path(path, "'..' would leave the vault")),
                _ => {
                    if !normalized.is_empty() {
                        normalized.push('/');
                    }
                    normalized.push_str(segment);
                }
            }
        }

        if normalized.is_empty() {
            return Err(invalid_path(path, "the path is empty"));
        }
        Ok(Self(normalized))
    }

    /// The normalized path, always with `/` separators.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The last segment, such as `Note.md`.
    pub fn file_name(&self) -> &str {
        self.0
            .rsplit_once('/')
            .map_or(self.0.as_str(), |(_, name)| name)
    }

    /// The folder that contains this entry, or `None` at the vault root.
    pub fn parent(&self) -> Option<&str> {
        self.0.rsplit_once('/').map(|(parent, _)| parent)
    }

    /// The extension after the last dot of the file name, if it has one.
    pub fn extension(&self) -> Option<&str> {
        let (stem, extension) = self.file_name().rsplit_once('.')?;
        (!stem.is_empty() && !extension.is_empty()).then_some(extension)
    }

    /// Whether the entry is a Markdown note by extension.
    pub fn is_markdown(&self) -> bool {
        self.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
    }

    /// Appends a vault-relative path, rejecting anything that would leave the vault.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::InvalidPath`] when `relative` is not a valid vault path.
    pub fn join(&self, relative: &str) -> Result<Self> {
        let relative = Self::new(relative)?;
        Self::new(&format!("{self}/{relative}"))
    }

    /// The path this entry takes inside the vault's trash folder.
    pub fn in_trash(&self) -> Self {
        Self(format!("{TRASH_DIR}/{self}"))
    }
}

impl fmt::Display for VaultPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for VaultPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl TryFrom<&str> for VaultPath {
    type Error = VaultError;

    fn try_from(path: &str) -> Result<Self> {
        Self::new(path)
    }
}

impl TryFrom<String> for VaultPath {
    type Error = VaultError;

    fn try_from(path: String) -> Result<Self> {
        Self::new(&path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_redundant_separators_and_current_folder_segments() {
        assert_eq!(
            VaultPath::new("./Notes//UX/./Hierarchy.md")
                .unwrap()
                .as_str(),
            "Notes/UX/Hierarchy.md"
        );
        assert_eq!(VaultPath::new("Notes/").unwrap().as_str(), "Notes");
    }

    #[test]
    fn keeps_spaces_and_punctuation_from_real_folders() {
        assert_eq!(
            VaultPath::new("Personal & Identity/Working agreement.md")
                .unwrap()
                .as_str(),
            "Personal & Identity/Working agreement.md"
        );
    }

    #[test]
    fn rejects_paths_that_would_leave_the_vault() {
        for path in ["", ".", "./", "/etc/passwd", "..", "../notes", "a/../../b"] {
            assert!(
                matches!(VaultPath::new(path), Err(VaultError::InvalidPath { .. })),
                "{path:?} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_separators_and_characters_that_are_not_portable() {
        for path in ["Notes\\a.md", "C:/notes", "a\0b"] {
            assert!(
                matches!(VaultPath::new(path), Err(VaultError::InvalidPath { .. })),
                "{path:?} should be rejected"
            );
        }
    }

    #[test]
    fn splits_the_path_into_name_parent_and_extension() {
        let path = VaultPath::new("Notes/UX/Affordances.md").unwrap();
        assert_eq!(path.file_name(), "Affordances.md");
        assert_eq!(path.parent(), Some("Notes/UX"));
        assert_eq!(path.extension(), Some("md"));
        assert!(path.is_markdown());

        let root = VaultPath::new("Welcome.md").unwrap();
        assert_eq!(root.parent(), None);
        assert!(root.is_markdown());

        assert_eq!(VaultPath::new("Notes/.hidden").unwrap().extension(), None);
        assert_eq!(VaultPath::new("Notes/README").unwrap().extension(), None);
        assert_eq!(
            VaultPath::new("Assets/photo.PNG").unwrap().extension(),
            Some("PNG")
        );
        assert!(!VaultPath::new("Assets/photo.PNG").unwrap().is_markdown());
    }

    #[test]
    fn joins_without_escaping_the_vault() {
        let folder = VaultPath::new("Notes/UX").unwrap();
        assert_eq!(
            folder.join("Draft.md").unwrap().as_str(),
            "Notes/UX/Draft.md"
        );
        assert!(folder.join("../Draft.md").is_err());
        assert!(folder.join("/Draft.md").is_err());
    }

    #[test]
    fn trash_paths_stay_inside_the_trash_folder() {
        let path = VaultPath::new("Notes/old.md").unwrap();
        assert_eq!(path.in_trash().as_str(), ".trash/Notes/old.md");
    }
}
