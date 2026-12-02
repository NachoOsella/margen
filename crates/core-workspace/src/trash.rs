//! Inspecting the vault's `.trash/` folder and restoring an item without overwriting a live note.
//!
//! [`Storage::list`] never reports hidden entries, so the trash cannot be enumerated through the
//! storage trait. The native `Workspace<LocalFs>` implementation reads `.trash/` through the root
//! `LocalFs` already exposes. Restoration stays on the storage trait: [`Storage::rename`] moves
//! the trashed file or folder out, and its no-overwrite contract chooses a free name instead of
//! replacing anything.
//!
//! A restore updates the workspace's path cache and index through the same reconciliation a
//! rescan uses, so a restored Markdown note is searchable immediately.

use core_vault::{Storage, TRASH_DIR, VaultError, VaultPath};

use crate::error::Result;
use crate::workspace::{Workspace, is_within};

/// How many free names a restore tries before giving up.
const MAX_RESTORE_ATTEMPTS: usize = 1024;

/// One entry waiting in the vault's trash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashItem {
    /// The path the entry had before it was deleted.
    original: VaultPath,
    /// Whether the entry is a folder.
    is_dir: bool,
    /// Where the trashed copy lives inside `.trash/`.
    source: VaultPath,
}

impl TrashItem {
    /// The path the entry had before it was deleted.
    pub fn original(&self) -> &VaultPath {
        &self.original
    }

    /// Whether the entry is a folder, including its contents.
    pub fn is_dir(&self) -> bool {
        self.is_dir
    }
}

impl<S: Storage> Workspace<S> {
    /// Restores a trashed entry to `target`, or to the first free name beside it.
    ///
    /// A live note is never replaced: when `target` is taken, `Note.md` becomes `Note 1.md`,
    /// `Note 2.md` and so on, and a folder `Notes` becomes `Notes 1`. The returned path is the
    /// one that was restored. The path cache and index are updated afterwards, so a restored
    /// Markdown note can be opened and searched without a rescan.
    ///
    /// `target` must be a visible path outside `.trash/`; restoring into hidden state would make
    /// the entry invisible to the storage listing.
    ///
    /// # Errors
    ///
    /// Fails when the trashed copy no longer exists, `target` is not a valid destination, the
    /// destination's parent is a file, or the storage refuses the move. A failed restore leaves
    /// the entry in the trash.
    pub async fn restore_trashed(
        &mut self,
        item: &TrashItem,
        target: &VaultPath,
    ) -> Result<VaultPath> {
        let trash = VaultPath::new(TRASH_DIR).expect("the trash name is a valid vault path");
        if !is_within(&item.source, &trash) {
            return Err(VaultError::InvalidPath {
                path: item.source.as_str().to_owned(),
                reason: "the item is not in the trash",
            }
            .into());
        }
        if is_within(target, &trash) {
            return Err(VaultError::InvalidPath {
                path: target.as_str().to_owned(),
                reason: "restore a trashed item outside the trash",
            }
            .into());
        }
        if is_hidden(target) {
            return Err(VaultError::InvalidPath {
                path: target.as_str().to_owned(),
                reason: "restore a trashed item to a visible path",
            }
            .into());
        }

        let mut attempt = 0;
        loop {
            let destination = if attempt == 0 {
                target.clone()
            } else {
                suffixed(target, attempt)?
            };
            match self.storage.rename(&item.source, &destination).await {
                Ok(()) => {
                    self.reconcile_paths().await?;
                    return Ok(destination);
                }
                Err(VaultError::AlreadyExists { .. }) if attempt < MAX_RESTORE_ATTEMPTS => {
                    attempt += 1;
                }
                Err(VaultError::AlreadyExists { .. }) => {
                    return Err(VaultError::AlreadyExists {
                        path: target.clone(),
                    }
                    .into());
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

/// `path` with `count` inserted before its extension: `Note.md` becomes `Note 1.md` and a folder
/// name gains ` 1` without an extension.
fn suffixed(path: &VaultPath, count: usize) -> Result<VaultPath> {
    let name = path.file_name();
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            (stem, Some(extension))
        }
        _ => (name, None),
    };
    let name = match extension {
        Some(extension) => format!("{stem} {count}.{extension}"),
        None => format!("{stem} {count}"),
    };
    match path.parent() {
        Some(parent) => Ok(VaultPath::new(parent)?.join(&name)?),
        None => Ok(VaultPath::new(&name)?),
    }
}

/// Whether any component of `path` is hidden, which the storage listing never reports.
fn is_hidden(path: &VaultPath) -> bool {
    path.as_str()
        .split('/')
        .any(|segment| segment.starts_with('.'))
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::fs;
    use std::io;
    use std::path::Path;

    use core_vault::TRASH_DIR;

    use super::{TrashItem, Workspace};
    use crate::error::Result;
    use core_vault::{LocalFs, VaultError, VaultPath};

    /// Written beside a bucket before the bucket exists.
    const MANIFEST_SUFFIX: &str = ".manifest";
    /// Ownership line of a manifest written by `core_vault`.
    const MANIFEST_MAGIC: &str = "margen-trash-bucket v1";

    impl Workspace<LocalFs> {
        /// Lists the entries waiting in the vault's trash, oldest path first.
        ///
        /// Only deletions are listed. Originals displaced by a save are held by the storage for
        /// recovery but are not offered as deletions, matching
        /// [`LocalFs::restore_last_deleted`](core_vault::LocalFs::restore_last_deleted). Buckets
        /// from an older build without a manifest are listed by their top-level entries, and
        /// foreign folders under `.trash/` are ignored.
        ///
        /// The trash does not exist until the first deletion; a vault without one returns an
        /// empty list.
        ///
        /// # Errors
        ///
        /// Fails when `.trash` is a symlink or cannot be listed.
        pub async fn list_trash(&self) -> Result<Vec<TrashItem>> {
            self.read_trash()
        }

        fn read_trash(&self) -> Result<Vec<TrashItem>> {
            let trash = self.storage.root().join(TRASH_DIR);
            let metadata = match fs::symlink_metadata(&trash) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Err(error) => return Err(VaultError::Io(error).into()),
            };
            let trash_path =
                VaultPath::new(TRASH_DIR).expect("the trash name is a valid vault path");
            if metadata.file_type().is_symlink() {
                return Err(VaultError::Symlink { path: trash_path }.into());
            }
            if !metadata.is_dir() {
                return Err(VaultError::InvalidPath {
                    path: TRASH_DIR.to_owned(),
                    reason: "the trash is not a folder",
                }
                .into());
            }

            let mut items = Vec::new();
            let buckets = fs::read_dir(&trash).map_err(VaultError::Io)?;
            for bucket in buckets {
                let bucket = bucket.map_err(VaultError::Io)?;
                let Ok(name) = bucket.file_name().into_string() else {
                    continue;
                };
                // Foreign folders do not share the bucket naming, and an older build's buckets
                // may carry no manifest.
                let Some(displaced) = bucket_shape(&name) else {
                    continue;
                };
                if displaced {
                    continue;
                }
                match bucket.file_type() {
                    Ok(file_type) if file_type.is_dir() => {}
                    _ => continue,
                }

                match manifest_original(&trash, &name) {
                    Some(original) => {
                        let Some(is_dir) = entry_kind(&bucket.path().join(original.as_str()))
                        else {
                            continue;
                        };
                        let Ok(source) = bucket_source(&name, original.as_str()) else {
                            continue;
                        };
                        items.push(TrashItem {
                            original,
                            is_dir,
                            source,
                        });
                    }
                    None => {
                        let Ok(children) = fs::read_dir(bucket.path()) else {
                            continue;
                        };
                        for child in children {
                            let Ok(child) = child else {
                                continue;
                            };
                            let Ok(child_name) = child.file_name().into_string() else {
                                continue;
                            };
                            let Some(is_dir) = entry_kind(&child.path()) else {
                                continue;
                            };
                            let Ok(original) = VaultPath::new(&child_name) else {
                                continue;
                            };
                            let Ok(source) = bucket_source(&name, &child_name) else {
                                continue;
                            };
                            items.push(TrashItem {
                                original,
                                is_dir,
                                source,
                            });
                        }
                    }
                }
            }

            items.sort_by(|left, right| {
                left.original
                    .cmp(&right.original)
                    .then_with(|| left.source.cmp(&right.source))
            });
            Ok(items)
        }
    }

    /// `<nanos>-<pid>-<n>`, with `-d` for an original displaced by a save.
    ///
    /// Mirrors the bucket names `core_vault` writes; a folder that does not match was not created
    /// by Margen and is never presented as a deletion.
    fn bucket_shape(name: &str) -> Option<bool> {
        let mut parts = name.split('-');
        parts.next()?.parse::<u64>().ok()?;
        parts.next()?.parse::<u64>().ok()?;
        parts.next()?.parse::<u64>().ok()?;
        match parts.next() {
            None => Some(false),
            Some("d") if parts.next().is_none() => Some(true),
            Some(_) => None,
        }
    }

    /// The original path recorded beside `bucket`, when it carries our delete manifest.
    fn manifest_original(trash: &Path, bucket: &str) -> Option<VaultPath> {
        let manifest = trash.join(format!("{bucket}{MANIFEST_SUFFIX}"));
        let metadata = fs::symlink_metadata(&manifest).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let text = fs::read_to_string(&manifest).ok()?;
        let mut lines = text.lines();
        if lines.next()? != MANIFEST_MAGIC {
            return None;
        }
        let mut kind = None;
        let mut original = None;
        for line in lines {
            if let Some(value) = line.strip_prefix("kind=") {
                kind = Some(value);
            } else if let Some(value) = line.strip_prefix("original=") {
                original = VaultPath::new(value).ok();
            }
        }
        if kind == Some("delete") {
            original
        } else {
            None
        }
    }

    /// The vault path of `relative` inside the trash bucket `bucket`.
    fn bucket_source(bucket: &str, relative: &str) -> core_vault::Result<VaultPath> {
        VaultPath::new(TRASH_DIR)?.join(bucket)?.join(relative)
    }

    /// Whether the entry at `path` is a folder or a file, without following a symlink.
    fn entry_kind(path: &Path) -> Option<bool> {
        let metadata = fs::symlink_metadata(path).ok()?;
        if metadata.file_type().is_symlink() {
            return None;
        }
        if metadata.is_dir() {
            Some(true)
        } else if metadata.is_file() {
            Some(false)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    #[test]
    fn suffixes_files_and_folders_without_losing_the_extension() {
        assert_eq!(suffixed(&path("Note.md"), 1).unwrap().as_str(), "Note 1.md");
        assert_eq!(
            suffixed(&path("Notes/Note.tar.md"), 2).unwrap().as_str(),
            "Notes/Note.tar 2.md"
        );
        assert_eq!(suffixed(&path("Notes"), 1).unwrap().as_str(), "Notes 1");
        assert_eq!(
            suffixed(&path("Notes/Sub"), 3).unwrap().as_str(),
            "Notes/Sub 3"
        );
        // A leading dot is part of the name, not an empty stem.
        assert_eq!(suffixed(&path(".hidden"), 1).unwrap().as_str(), ".hidden 1");
    }

    #[test]
    fn hidden_paths_are_detected_at_every_level() {
        assert!(is_hidden(&path(".app/secret.md")));
        assert!(is_hidden(&path("Notes/.secret.md")));
        assert!(!is_hidden(&path("Notes/Secret.md")));
        assert!(!is_hidden(&path("Notes")));
    }
}
