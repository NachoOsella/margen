use std::collections::BTreeSet;

use core_vault::VaultPath;

use crate::error::{Result, SyncError};

/// Names the copy that keeps the remote version of a conflicted note.
///
/// The copy stays next to the original and keeps its extension:
/// `notes/Plan.md` becomes `notes/Plan (conflict 2026-11-29).md`. When that name is already
/// taken, a numeric suffix goes inside the parentheses: `Plan (conflict 2026-11-29 2).md`,
/// then `3`, and so on. `taken` must hold every path the plan can see, including copies created
/// earlier in the same plan.
///
/// `date` is the `YYYY-MM-DD` part of a date. A value with characters that vault paths forbid,
/// such as `:`, returns [`SyncError::InvalidPath`].
///
/// ```
/// use std::collections::BTreeSet;
/// use core_sync::conflict_copy_path;
/// use core_vault::VaultPath;
///
/// let note = VaultPath::new("notes/Plan.md").unwrap();
/// let path = conflict_copy_path(&note, "2026-11-29", &BTreeSet::new()).unwrap();
/// assert_eq!(path.as_str(), "notes/Plan (conflict 2026-11-29).md");
/// ```
pub fn conflict_copy_path(
    path: &VaultPath,
    date: &str,
    taken: &BTreeSet<VaultPath>,
) -> Result<VaultPath> {
    let (folder, name) = match path.as_str().rsplit_once('/') {
        Some((folder, name)) => (Some(folder), name),
        None => (None, path.as_str()),
    };
    let (stem, extension) = split_extension(name);

    let mut index = 1usize;
    loop {
        let suffix = if index == 1 {
            format!("(conflict {date})")
        } else {
            format!("(conflict {date} {index})")
        };

        let mut candidate = String::new();
        if let Some(folder) = folder {
            candidate.push_str(folder);
            candidate.push('/');
        }
        candidate.push_str(stem);
        candidate.push(' ');
        candidate.push_str(&suffix);
        if let Some(extension) = extension {
            candidate.push('.');
            candidate.push_str(extension);
        }

        let candidate = VaultPath::new(&candidate).map_err(SyncError::InvalidPath)?;
        if !taken.contains(&candidate) {
            return Ok(candidate);
        }
        index += 1;
    }
}

/// Splits at the last dot, leaving a leading dot as part of the stem: `.notes` has no extension
/// and `plan.md` has the extension `md`.
fn split_extension(name: &str) -> (&str, Option<&str>) {
    match name.rfind('.') {
        Some(0) | None => (name, None),
        Some(dot) => (&name[..dot], Some(&name[dot + 1..])),
    }
}
