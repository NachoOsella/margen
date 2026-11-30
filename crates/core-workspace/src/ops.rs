//! Creating and trashing entries, daily notes, templates and attachments.

use std::collections::BTreeSet;

use core_vault::{Storage, VaultError, VaultPath};

use crate::clock::Timestamp;
use crate::error::{Result, WorkspaceError};
use crate::template::render_template;
use crate::workspace::Workspace;

/// The note of the day and whether this call created it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DailyNote {
    /// Vault path of the daily note, after applying the configured folder and date format.
    pub path: VaultPath,
    /// `true` when the note was written by this call; `false` when it already existed.
    pub created: bool,
}

impl<S: Storage> Workspace<S> {
    /// Creates an empty note named `Untitled`, or `Untitled 1`, `Untitled 2`... when those names
    /// are taken in `folder`. A missing folder is created. `None` means the vault root.
    ///
    /// # Errors
    ///
    /// Fails when `folder` is an existing file or the storage cannot write the note.
    pub async fn create_note(&mut self, folder: Option<&VaultPath>) -> Result<VaultPath> {
        self.check_folder(folder)?;
        let path = self.unique_child(folder, "Untitled", ChildKind::Note)?;
        self.storage.write_atomic(&path, b"").await?;
        self.index.upsert(path.clone(), "");
        self.insert_path(&path, false);
        Ok(path)
    }

    /// Creates a folder named `Untitled`, or `Untitled 1`... when those names are taken in
    /// `parent`. `None` means the vault root.
    ///
    /// # Errors
    ///
    /// Fails when `parent` is an existing file or the storage cannot create the folder.
    pub async fn create_folder(&mut self, parent: Option<&VaultPath>) -> Result<VaultPath> {
        self.check_folder(parent)?;
        let path = self.unique_child(parent, "Untitled", ChildKind::Folder)?;
        self.storage.create_dir(&path).await?;
        self.insert_path(&path, true);
        Ok(path)
    }

    /// Moves a note or folder into the vault's trash and drops it from the index.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot trash the entry. The caller can offer to restore it with the
    /// path reported by the storage.
    pub async fn delete(&mut self, path: &VaultPath) -> Result<()> {
        self.storage.delete(path).await?;
        self.forget(path);
        Ok(())
    }

    /// Opens today's daily note, creating it from the configured folder, date format and template
    /// when it does not exist.
    ///
    /// The template is read before anything is written, so a missing template fails without
    /// creating a note. An existing note is returned untouched.
    ///
    /// # Errors
    ///
    /// Fails when the settings produce an invalid path, the template cannot be read, or the
    /// storage cannot write the note.
    pub async fn daily_note(&mut self, now: Timestamp) -> Result<DailyNote> {
        let daily = &self.settings.daily_notes;
        let date = now.format_date(&daily.date_format);
        if date.is_empty() {
            return Err(VaultError::InvalidPath {
                path: daily.date_format.clone(),
                reason: "the daily note date format produced an empty name",
            }
            .into());
        }
        let file = format!("{date}.md");
        let folder = daily.folder.trim();
        let path = if folder.is_empty() {
            VaultPath::new(&file)?
        } else {
            VaultPath::new(folder)?.join(&file)?
        };

        match self.entries.get(&path) {
            Some(false) => {
                return Ok(DailyNote {
                    path,
                    created: false,
                });
            }
            Some(true) => return Err(VaultError::AlreadyExists { path }.into()),
            None => {}
        }

        let template = daily.template.trim();
        let source = if template.is_empty() {
            String::new()
        } else {
            let template = VaultPath::new(template)?;
            let template_source = self.storage.read_to_string(&template).await?;
            render_template(&template_source, &title_of(&path), now)
        };
        self.storage.write_atomic(&path, source.as_bytes()).await?;
        self.index.upsert(path.clone(), &source);
        self.insert_path(&path, false);
        Ok(DailyNote {
            path,
            created: true,
        })
    }

    /// Inserts a rendered template into a note at byte offset `at`.
    ///
    /// `{{title}}` becomes the note's title; `{{date}}`, `{{time}}` and `{{date:FORMAT}}` use
    /// `now`. The note and the index are updated after an atomic write.
    ///
    /// # Errors
    ///
    /// Fails when `note` is not a Markdown note, the offset is not a character boundary, either
    /// file cannot be read, or the note cannot be written.
    pub async fn insert_template(
        &mut self,
        note: &VaultPath,
        at: usize,
        template: &VaultPath,
        now: Timestamp,
    ) -> Result<()> {
        if !note.is_markdown() {
            return Err(VaultError::InvalidPath {
                path: note.as_str().to_owned(),
                reason: "templates are inserted into Markdown notes",
            }
            .into());
        }
        let template_source = self.storage.read_to_string(template).await?;
        let source = self.storage.read_to_string(note).await?;
        if !source.is_char_boundary(at) {
            return Err(WorkspaceError::NotCharBoundary {
                path: note.clone(),
                offset: at,
            });
        }

        let rendered = render_template(&template_source, &title_of(note), now);
        let mut updated = String::with_capacity(source.len() + rendered.len());
        updated.push_str(&source[..at]);
        updated.push_str(&rendered);
        updated.push_str(&source[at..]);

        self.storage.write_atomic(note, updated.as_bytes()).await?;
        self.index.upsert(note.clone(), &updated);
        Ok(())
    }

    /// The first free name for an attachment, inside the configured attachment folder.
    ///
    /// `image.png` becomes `image 1.png`, `image 2.png`... when earlier names exist. Directory
    /// components in `file_name` are dropped. The vault root is used when the configured folder
    /// is empty. Nothing is written; the caller stores the bytes at the returned path and reports
    /// the new file with [`Change::Created`](crate::Change), or lets the watcher report it, before
    /// asking for another name.
    ///
    /// # Errors
    ///
    /// Fails when the name is empty, hidden or not a valid vault path, or the configured folder
    /// is an existing file.
    pub fn attachment_path(&self, file_name: &str) -> Result<VaultPath> {
        let name = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
        if name.is_empty() || name == "." || name == ".." || name.starts_with('.') {
            return Err(VaultError::InvalidPath {
                path: file_name.to_owned(),
                reason: "attachment names must be visible file names",
            }
            .into());
        }
        let folder = match self.settings.files.attachment_folder.trim() {
            "" => None,
            folder => Some(VaultPath::new(folder)?),
        };
        self.check_folder(folder.as_ref())?;

        let existing = self.child_names(folder.as_ref(), false);
        let (stem, extension) = split_name(name);
        let mut count = 0;
        loop {
            let candidate = match (count, extension) {
                (0, _) => name.to_owned(),
                (count, Some(extension)) => format!("{stem} {count}.{extension}"),
                (count, None) => format!("{stem} {count}"),
            };
            if !existing.contains(&candidate.to_lowercase()) {
                return join_child(folder.as_ref(), &candidate);
            }
            count += 1;
        }
    }

    /// Lowercase names of the direct children of `folder` of one kind.
    fn child_names(&self, folder: Option<&VaultPath>, folders: bool) -> BTreeSet<String> {
        self.entries
            .iter()
            .filter(|(path, is_dir)| {
                **is_dir == folders && path.parent() == folder.map(VaultPath::as_str)
            })
            .map(|(path, _)| path.file_name().to_lowercase())
            .collect()
    }

    /// The first free `Untitled`, `Untitled 1`... note or folder in `folder`.
    fn unique_child(
        &self,
        folder: Option<&VaultPath>,
        base: &str,
        kind: ChildKind,
    ) -> Result<VaultPath> {
        let existing = self.child_names(folder, kind == ChildKind::Folder);
        let extension = if kind == ChildKind::Folder { "" } else { ".md" };
        let mut count = 0;
        loop {
            let name = match count {
                0 => format!("{base}{extension}"),
                count => format!("{base} {count}{extension}"),
            };
            if !existing.contains(&name.to_lowercase()) {
                return join_child(folder, &name);
            }
            count += 1;
        }
    }
}

/// Which cache entries a generated name competes with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChildKind {
    Note,
    Folder,
}

/// Builds a child path of an optional folder.
fn join_child(folder: Option<&VaultPath>, name: &str) -> Result<VaultPath> {
    match folder {
        Some(folder) => Ok(folder.join(name)?),
        None => Ok(VaultPath::new(name)?),
    }
}

/// A note's title: its file name without `.md`.
fn title_of(path: &VaultPath) -> String {
    let name = path.file_name();
    if path.is_markdown() {
        name[..name.len() - 3].to_owned()
    } else {
        name.to_owned()
    }
}

/// Splits `name` at its last dot, keeping hidden names and names without an extension whole.
fn split_name(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            (stem, Some(extension))
        }
        _ => (name, None),
    }
}
