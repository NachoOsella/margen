//! Pinned notes, folders and searches, stored in `.app/bookmarks.toml`.
//!
//! ```
//! use core_vault::VaultPath;
//! use core_workspace::{Bookmark, Bookmarks};
//!
//! let mut bookmarks = Bookmarks::default();
//! let note = Bookmark::Note {
//!     path: VaultPath::new("Notes/One.md").unwrap(),
//!     title: "One".to_owned(),
//! };
//! assert!(bookmarks.add(note.clone()));
//! assert!(!bookmarks.add(note));
//! assert_eq!(Bookmarks::parse(&bookmarks.to_toml()).unwrap(), bookmarks);
//! ```
//!
//! The file is written by [`Bookmarks::to_toml`] and read by [`Bookmarks::parse`]:
//!
//! ```toml
//! [[bookmark]]
//! kind = "note"
//! path = "Notes/One.md"
//! title = "One"
//! ```
//!
//! Unknown keys are ignored, so a newer version can add fields without making older builds fail.
//! A record with an unknown kind, an invalid path, or a missing field is reported with its line
//! number instead of being dropped silently.

use std::fmt;

use core_vault::{Storage, VaultError, VaultPath};

use crate::error::Result;
use crate::workspace::{Workspace, rebase};

/// Vault-relative path of the bookmarks file. It lives beside `settings.toml` and syncs with the
/// vault.
pub const BOOKMARKS_PATH: &str = ".app/bookmarks.toml";

/// A pinned target: a note, a folder or a saved search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bookmark {
    /// A note opened by the bookmark.
    Note { path: VaultPath, title: String },
    /// A folder shown in the explorer.
    Folder { path: VaultPath, title: String },
    /// A search query run when the bookmark is opened.
    Search { query: String, title: String },
}

impl Bookmark {
    /// The label shown for the bookmark.
    pub fn title(&self) -> &str {
        match self {
            Self::Note { title, .. } | Self::Folder { title, .. } | Self::Search { title, .. } => {
                title
            }
        }
    }

    /// The pinned path, for notes and folders.
    pub fn path(&self) -> Option<&VaultPath> {
        match self {
            Self::Note { path, .. } | Self::Folder { path, .. } => Some(path),
            Self::Search { .. } => None,
        }
    }

    /// The saved query, for searches.
    pub fn query(&self) -> Option<&str> {
        match self {
            Self::Search { query, .. } => Some(query),
            Self::Note { .. } | Self::Folder { .. } => None,
        }
    }

    /// Whether two bookmarks pin the same target. Titles do not take part, so pinning an already
    /// pinned note does not create a second entry.
    pub fn is_same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Note { path: left, .. }, Self::Note { path: right, .. })
            | (Self::Folder { path: left, .. }, Self::Folder { path: right, .. }) => left == right,
            (Self::Search { query: left, .. }, Self::Search { query: right, .. }) => left == right,
            _ => false,
        }
    }
}

/// The ordered list of pinned targets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookmarks {
    items: Vec<Bookmark>,
}

impl Bookmarks {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// The pinned targets in display order.
    pub fn items(&self) -> &[Bookmark] {
        &self.items
    }

    /// The number of pinned targets.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether nothing is pinned.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Pins `bookmark` at the end unless the same target is already pinned.
    ///
    /// Returns `true` when the bookmark was added and `false` when the target was already there.
    /// The existing title is kept, so pinning a renamed note does not reorder the list.
    pub fn add(&mut self, bookmark: Bookmark) -> bool {
        if self.items.iter().any(|item| item.is_same_target(&bookmark)) {
            return false;
        }
        self.items.push(bookmark);
        true
    }

    /// Removes the bookmark with the same target as `bookmark`, ignoring its title.
    ///
    /// Returns `true` when an entry was removed.
    pub fn remove(&mut self, bookmark: &Bookmark) -> bool {
        match self
            .items
            .iter()
            .position(|item| item.is_same_target(bookmark))
        {
            Some(index) => {
                self.items.remove(index);
                true
            }
            None => false,
        }
    }

    /// Removes the bookmark at `index`, returning it, or `None` when the index is out of bounds.
    pub fn remove_index(&mut self, index: usize) -> Option<Bookmark> {
        if index >= self.items.len() {
            return None;
        }
        Some(self.items.remove(index))
    }

    /// Moves the bookmark at `from` to `to`, keeping the other entries in order.
    ///
    /// Returns `false` without changing anything when either index is out of bounds. Moving an
    /// entry onto its own index succeeds and changes nothing.
    pub fn move_index(&mut self, from: usize, to: usize) -> bool {
        if from >= self.items.len() || to >= self.items.len() {
            return false;
        }
        if from == to {
            return true;
        }
        let bookmark = self.items.remove(from);
        self.items.insert(to, bookmark);
        true
    }

    /// Rebases pinned paths that a rename moved.
    ///
    /// A rename moves the pinned path itself and everything below it, so a pinned note
    /// `Notes/One.md` and a pinned folder `Notes/Daily` both follow when `Notes` becomes
    /// `Archive`. Search queries and titles are left as written.
    ///
    /// Returns the number of bookmarks that changed.
    ///
    /// ```
    /// use core_vault::VaultPath;
    /// use core_workspace::{Bookmark, Bookmarks};
    ///
    /// let mut bookmarks = Bookmarks::default();
    /// bookmarks.add(Bookmark::Folder {
    ///     path: VaultPath::new("Notes/Daily").unwrap(),
    ///     title: "Daily".to_owned(),
    /// });
    /// assert_eq!(
    ///     bookmarks.retarget_rename(
    ///         &VaultPath::new("Notes").unwrap(),
    ///         &VaultPath::new("Archive").unwrap(),
    ///     ),
    ///     1
    /// );
    /// assert_eq!(bookmarks.items()[0].path().unwrap().as_str(), "Archive/Daily");
    /// ```
    pub fn retarget_rename(&mut self, old_path: &VaultPath, new_path: &VaultPath) -> usize {
        if old_path == new_path {
            return 0;
        }
        let mut changed = 0;
        for bookmark in &mut self.items {
            match bookmark {
                Bookmark::Note { path, .. } | Bookmark::Folder { path, .. } => {
                    if let Some(retargeted) = rebase(path, old_path, new_path) {
                        *path = retargeted;
                        changed += 1;
                    }
                }
                Bookmark::Search { .. } => {}
            }
        }
        changed
    }

    /// Reads the TOML written by [`Bookmarks::to_toml`].
    ///
    /// # Errors
    ///
    /// Returns [`BookmarksError`] with the line of a record that is not one this build
    /// understands.
    pub fn parse(source: &str) -> std::result::Result<Self, BookmarksError> {
        let mut items = Vec::new();
        let mut current: Option<Draft> = None;
        for (offset, raw) in source.lines().enumerate() {
            let line = offset + 1;
            let text = raw.trim();
            if text.is_empty() || text.starts_with('#') {
                continue;
            }
            if text == "[[bookmark]]" {
                if let Some(draft) = current.take() {
                    items.push(draft.finish()?);
                }
                current = Some(Draft {
                    line,
                    kind: None,
                    path: None,
                    query: None,
                    title: None,
                });
                continue;
            }
            let Some(draft) = current.as_mut() else {
                return Err(BookmarksError::new(
                    line,
                    "expected [[bookmark]] before the fields of a bookmark",
                ));
            };
            let Some((key, value)) = text.split_once('=') else {
                return Err(BookmarksError::new(line, "expected key = \"value\""));
            };
            let value = parse_string(value.trim())
                .ok_or_else(|| BookmarksError::new(line, "expected a quoted string"))?;
            match key.trim() {
                "kind" => draft.kind = Some(value),
                "path" => draft.path = Some(value),
                "query" => draft.query = Some(value),
                "title" => draft.title = Some(value),
                // Forward compatibility: a field written by a newer version is ignored.
                _ => {}
            }
        }
        if let Some(draft) = current {
            items.push(draft.finish()?);
        }
        Ok(Self { items })
    }

    /// Writes the file format read by [`Bookmarks::parse`].
    pub fn to_toml(&self) -> String {
        let mut output = String::from("# Margen bookmarks: pinned notes, folders and searches.\n");
        for bookmark in &self.items {
            output.push_str("\n[[bookmark]]\n");
            match bookmark {
                Bookmark::Note { path, title } => {
                    output.push_str("kind = \"note\"\npath = ");
                    push_string(&mut output, path.as_str());
                    output.push_str("\ntitle = ");
                    push_string(&mut output, title);
                    output.push('\n');
                }
                Bookmark::Folder { path, title } => {
                    output.push_str("kind = \"folder\"\npath = ");
                    push_string(&mut output, path.as_str());
                    output.push_str("\ntitle = ");
                    push_string(&mut output, title);
                    output.push('\n');
                }
                Bookmark::Search { query, title } => {
                    output.push_str("kind = \"search\"\nquery = ");
                    push_string(&mut output, query);
                    output.push_str("\ntitle = ");
                    push_string(&mut output, title);
                    output.push('\n');
                }
            }
        }
        output
    }
}

impl<S: Storage> Workspace<S> {
    /// Reads `.app/bookmarks.toml`, or an empty list when the file does not exist.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot read the file or its contents are not the format written by
    /// [`Bookmarks::to_toml`].
    pub async fn load_bookmarks(&self) -> Result<Bookmarks> {
        let path =
            VaultPath::new(BOOKMARKS_PATH).expect("the bookmarks path is a valid vault path");
        match self.storage.read_to_string(&path).await {
            Ok(source) => Ok(Bookmarks::parse(&source)?),
            Err(VaultError::NotFound { .. }) => Ok(Bookmarks::default()),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes `.app/bookmarks.toml` atomically, replacing the previous list.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot write the file.
    pub async fn save_bookmarks(&self, bookmarks: &Bookmarks) -> Result<()> {
        let path =
            VaultPath::new(BOOKMARKS_PATH).expect("the bookmarks path is a valid vault path");
        self.storage
            .write_atomic(&path, bookmarks.to_toml().as_bytes())
            .await?;
        Ok(())
    }
}

/// A bookmark record being read, before its kind decides which fields are required.
struct Draft {
    line: usize,
    kind: Option<String>,
    path: Option<String>,
    query: Option<String>,
    title: Option<String>,
}

impl Draft {
    fn finish(self) -> std::result::Result<Bookmark, BookmarksError> {
        let Self {
            line,
            kind,
            path,
            query,
            title,
        } = self;
        let title = title
            .ok_or_else(|| BookmarksError::new(line, "a bookmark needs a title = \"...\" field"))?;
        match kind.as_deref() {
            Some("note") => Ok(Bookmark::Note {
                path: vault_path(line, path)?,
                title,
            }),
            Some("folder") => Ok(Bookmark::Folder {
                path: vault_path(line, path)?,
                title,
            }),
            Some("search") => Ok(Bookmark::Search {
                query: query.ok_or_else(|| {
                    BookmarksError::new(line, "a search bookmark needs a query field")
                })?,
                title,
            }),
            Some(kind) => Err(BookmarksError::new(
                line,
                format!("unknown bookmark kind {kind:?}; expected note, folder or search"),
            )),
            None => Err(BookmarksError::new(
                line,
                "a bookmark needs a kind = \"note\", \"folder\" or \"search\" field",
            )),
        }
    }
}

/// The validated path of a note or folder bookmark.
fn vault_path(line: usize, path: Option<String>) -> std::result::Result<VaultPath, BookmarksError> {
    let path = path
        .ok_or_else(|| BookmarksError::new(line, "a note or folder bookmark needs a path field"))?;
    VaultPath::new(&path).map_err(|error| BookmarksError::new(line, error.to_string()))
}

/// Something `.app/bookmarks.toml` contains that this build cannot read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarksError {
    line: usize,
    message: String,
}

impl BookmarksError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }

    /// The one-based line of the bookmark record that failed.
    pub fn line(&self) -> usize {
        self.line
    }

    /// What is wrong with the record.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for BookmarksError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {} of {BOOKMARKS_PATH}: {}",
            self.line, self.message
        )
    }
}

impl std::error::Error for BookmarksError {}

/// Reads a TOML basic string written by [`push_string`].
fn parse_string(value: &str) -> Option<String> {
    let inner = value.strip_prefix('"')?.strip_suffix('"')?;
    let mut output = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(character) = chars.next() {
        match character {
            '"' => return None,
            '\\' => match chars.next()? {
                '"' => output.push('"'),
                '\\' => output.push('\\'),
                'b' => output.push('\u{08}'),
                'f' => output.push('\u{0c}'),
                'n' => output.push('\n'),
                'r' => output.push('\r'),
                't' => output.push('\t'),
                'u' => output.push(hex_escape(&mut chars, 4)?),
                'U' => output.push(hex_escape(&mut chars, 8)?),
                _ => return None,
            },
            character if character.is_control() => return None,
            character => output.push(character),
        }
    }
    Some(output)
}

/// Reads `digits` hexadecimal digits as one Unicode scalar.
fn hex_escape(chars: &mut std::str::Chars<'_>, digits: usize) -> Option<char> {
    let mut value = 0_u32;
    for _ in 0..digits {
        value = value
            .checked_mul(16)?
            .checked_add(chars.next()?.to_digit(16)?)?;
    }
    char::from_u32(value)
}

/// Writes `value` as a TOML basic string, escaping quotes, backslashes and control characters.
fn push_string(output: &mut String, value: &str) {
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{08}' => output.push_str("\\b"),
            '\u{0c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character.is_control() => {
                use std::fmt::Write;
                let _ = write!(output, "\\u{:04X}", u32::from(character));
            }
            character => output.push(character),
        }
    }
    output.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    fn note(value: &str, title: &str) -> Bookmark {
        Bookmark::Note {
            path: path(value),
            title: title.to_owned(),
        }
    }

    fn folder(value: &str, title: &str) -> Bookmark {
        Bookmark::Folder {
            path: path(value),
            title: title.to_owned(),
        }
    }

    fn search(query: &str, title: &str) -> Bookmark {
        Bookmark::Search {
            query: query.to_owned(),
            title: title.to_owned(),
        }
    }

    #[test]
    fn round_trips_every_kind_in_display_order() {
        let bookmarks = Bookmarks {
            items: vec![
                note("Notes/One.md", "One"),
                folder("Notes", "Notes"),
                search("tag:idea", "Ideas"),
            ],
        };

        let parsed = Bookmarks::parse(&bookmarks.to_toml()).unwrap();

        assert_eq!(parsed, bookmarks);
        assert_eq!(parsed.items()[0], note("Notes/One.md", "One"));
    }

    #[test]
    fn round_trips_quotes_backslashes_newlines_and_control_characters() {
        let title = "A \"quoted\" title\\with\nnewlines\tand \u{1} control";
        let bookmarks = Bookmarks {
            items: vec![note("Notes/Quote\".md", title)],
        };

        let parsed = Bookmarks::parse(&bookmarks.to_toml()).unwrap();

        assert_eq!(parsed, bookmarks);
    }

    #[test]
    fn an_empty_file_is_an_empty_list() {
        assert_eq!(Bookmarks::parse("").unwrap(), Bookmarks::default());
        assert_eq!(
            Bookmarks::parse("# only a comment\n\n").unwrap(),
            Bookmarks::default()
        );
        assert_eq!(
            Bookmarks::default().to_toml().trim(),
            "# Margen bookmarks: pinned notes, folders and searches."
        );
    }

    #[test]
    fn unknown_keys_are_ignored_for_forward_compatibility() {
        let source =
            "[[bookmark]]\nkind = \"note\"\npath = \"A.md\"\ntitle = \"A\"\nfuture = \"value\"\n";
        assert_eq!(
            Bookmarks::parse(source).unwrap().items(),
            [note("A.md", "A")]
        );
    }

    #[test]
    fn a_bad_record_reports_its_line() {
        for source in [
            "kind = \"note\"\npath = \"A.md\"\ntitle = \"A\"\n",
            "[[bookmark]]\nkind = \"link\"\npath = \"A.md\"\ntitle = \"A\"\n",
            "[[bookmark]]\nkind = \"note\"\ntitle = \"A\"\n",
            "[[bookmark]]\nkind = \"note\"\npath = \"../A.md\"\ntitle = \"A\"\n",
            "[[bookmark]]\nkind = \"search\"\ntitle = \"A\"\n",
            "[[bookmark]]\nkind = \"note\"\npath = A.md\ntitle = \"A\"\n",
        ] {
            let error = Bookmarks::parse(source).unwrap_err();
            assert!(error.line() >= 1, "{source:?}");
            assert!(error.to_string().contains(BOOKMARKS_PATH), "{source:?}");
        }
    }

    #[test]
    fn add_deduplicates_by_target_and_keeps_the_first_title() {
        let mut bookmarks = Bookmarks::default();

        assert!(bookmarks.add(note("A.md", "First")));
        assert!(!bookmarks.add(note("A.md", "Second")));
        assert!(bookmarks.add(folder("A.md", "Folder")));
        assert!(bookmarks.add(search("tag:a", "Search")));
        assert!(!bookmarks.add(search("tag:a", "Another")));

        assert_eq!(bookmarks.items().len(), 3);
        assert_eq!(bookmarks.items()[0].title(), "First");
    }

    #[test]
    fn remove_matches_the_target_and_ignores_the_title() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.add(note("A.md", "First"));

        assert!(bookmarks.remove(&note("A.md", "Renamed")));
        assert!(!bookmarks.remove(&note("A.md", "First")));
        assert!(bookmarks.is_empty());
    }

    #[test]
    fn move_index_reorders_in_bounds_and_refuses_the_rest() {
        let mut bookmarks = Bookmarks::default();
        for name in ["A", "B", "C"] {
            bookmarks.add(note(&format!("{name}.md"), name));
        }

        assert!(bookmarks.move_index(0, 2));
        let titles: Vec<&str> = bookmarks.items().iter().map(Bookmark::title).collect();
        assert_eq!(titles, ["B", "C", "A"]);

        assert!(bookmarks.move_index(1, 1));
        assert!(!bookmarks.move_index(3, 0));
        assert!(!bookmarks.move_index(0, 3));
        let titles: Vec<&str> = bookmarks.items().iter().map(Bookmark::title).collect();
        assert_eq!(titles, ["B", "C", "A"]);
    }

    #[test]
    fn retarget_rename_moves_pinned_notes_and_folder_descendants() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.add(note("Notes/One.md", "One"));
        bookmarks.add(note("Notes/Two.md", "Two"));
        bookmarks.add(folder("Notes", "Notes"));
        bookmarks.add(folder("Notes/Sub", "Sub"));
        bookmarks.add(search("path:Notes", "Search"));

        let changed = bookmarks.retarget_rename(&path("Notes"), &path("Archive"));

        assert_eq!(changed, 4);
        assert_eq!(bookmarks.items()[0], note("Archive/One.md", "One"));
        assert_eq!(bookmarks.items()[1], note("Archive/Two.md", "Two"));
        assert_eq!(bookmarks.items()[2], folder("Archive", "Notes"));
        assert_eq!(bookmarks.items()[3], folder("Archive/Sub", "Sub"));
        assert_eq!(bookmarks.items()[4], search("path:Notes", "Search"));
    }

    #[test]
    fn retarget_rename_does_not_touch_similar_prefixes_or_search_queries() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.add(note("Notes2/One.md", "One"));
        bookmarks.add(folder("Notes2", "Notes 2"));
        bookmarks.add(search("Notes", "Search"));

        assert_eq!(
            bookmarks.retarget_rename(&path("Notes"), &path("Archive")),
            0
        );
        assert_eq!(bookmarks.items()[0], note("Notes2/One.md", "One"));
        assert_eq!(bookmarks.items()[1], folder("Notes2", "Notes 2"));
        assert_eq!(bookmarks.items()[2], search("Notes", "Search"));
    }

    #[test]
    fn retarget_rename_of_an_unchanged_path_is_a_no_op() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.add(note("A.md", "A"));

        assert_eq!(bookmarks.retarget_rename(&path("A.md"), &path("A.md")), 0);
        assert_eq!(bookmarks.items()[0], note("A.md", "A"));
    }
}
