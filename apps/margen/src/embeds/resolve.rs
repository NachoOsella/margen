//! Resolves embed targets to vault files from the listing alone, so a view never touches the
//! disk and a target can only name a file the vault listed.

use std::collections::{HashMap, HashSet};

/// The files of one vault, indexed for embed lookups.
#[derive(Debug, Default)]
pub struct Files {
    exact: HashSet<String>,
    /// Lowercased file name -> vault paths with that name.
    by_name: HashMap<String, Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Pdf,
    Audio,
    Video,
    Note,
    Other,
}

impl Kind {
    pub fn of(path: &str) -> Self {
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
        let Some((_, extension)) = name.rsplit_once('.') else {
            return Kind::Other;
        };
        match extension.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "ico" => Kind::Image,
            "pdf" => Kind::Pdf,
            "mp3" | "wav" | "ogg" | "oga" | "flac" | "m4a" | "opus" | "aac" => Kind::Audio,
            "mp4" | "webm" | "mov" | "mkv" | "ogv" => Kind::Video,
            "md" => Kind::Note,
            _ => Kind::Other,
        }
    }
}

impl Files {
    pub fn new(paths: impl IntoIterator<Item = String>) -> Self {
        let mut files = Self::default();
        for path in paths {
            let name = path.rsplit_once('/').map_or(path.as_str(), |(_, n)| n);
            files
                .by_name
                .entry(name.to_lowercase())
                .or_default()
                .push(path.clone());
            files.exact.insert(path);
        }
        files
    }

    /// Resolves `target`, as written in a note at `source`, to a listed file.
    ///
    /// Tried in order: relative to the note's folder, from the vault root, inside
    /// `attachment_folder`. With `loose`, a wikilink-style lookup by file name or path suffix
    /// anywhere in the vault follows. A target that climbs out of the vault, names a hidden
    /// segment (`.trash`, `.app`) or holds `\`, `:` or NUL never resolves, and neither does
    /// anything that is not in the listing.
    pub fn resolve(
        &self,
        source: &str,
        target: &str,
        attachment_folder: &str,
        loose: bool,
    ) -> Option<String> {
        let target = target.trim();
        if target.is_empty() {
            return None;
        }
        // The bases are tried in order and the first rejected candidate (climbs out of its base,
        // forbidden character) ends the list: a deeper base must not turn `../x` into a hit.
        // Markdown destinations are percent-decoded by the caller before they get here.
        let folder = source.rsplit_once('/').map_or("", |(folder, _)| folder);
        let bases: &[&str] = if target.starts_with('/') {
            &[""]
        } else if attachment_folder.trim().is_empty() {
            &[folder, ""]
        } else {
            &[folder, "", attachment_folder]
        };
        let mut candidates = Vec::new();
        for base in bases {
            let Some(candidate) = normalize(base, target) else {
                break;
            };
            candidates.push(candidate);
        }
        for candidate in &candidates {
            if let Some(found) = self.lookup(candidate) {
                return Some(found);
            }
        }
        if loose && !target.starts_with('/') {
            return self.by_suffix(source, target, attachment_folder);
        }
        None
    }

    fn lookup(&self, path: &str) -> Option<String> {
        if self.exact.contains(path) {
            return Some(path.to_owned());
        }
        let note = format!("{path}.md");
        self.exact.contains(&note).then_some(note)
    }

    fn by_suffix(&self, source: &str, target: &str, attachment_folder: &str) -> Option<String> {
        let mut segments = Vec::new();
        for segment in target.split('/') {
            match segment {
                "" | "." => {}
                ".." => return None,
                name => segments.push(name),
            }
        }
        let wanted = segments.join("/").to_lowercase();
        let name = segments.last()?.to_lowercase();
        let source_folder = source.rsplit_once('/').map_or("", |(folder, _)| folder);
        let attachments = attachment_folder.trim().trim_matches('/');
        let mut best: Option<(u8, usize, &String)> = None;
        for key in [name.clone(), format!("{name}.md")] {
            for path in self.by_name.get(&key).into_iter().flatten() {
                if path.split('/').any(|segment| segment.starts_with('.')) {
                    continue;
                }
                let lower = path.to_lowercase();
                let suffix = lower == wanted
                    || lower.ends_with(&format!("/{wanted}"))
                    || lower == format!("{wanted}.md")
                    || lower.ends_with(&format!("/{wanted}.md"));
                if !suffix {
                    continue;
                }
                let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
                let rank = if folder == source_folder {
                    0
                } else if !attachments.is_empty() && folder == attachments {
                    1
                } else {
                    2
                };
                let entry = (rank, path.len(), path);
                if best.is_none_or(|current| entry < current) {
                    best = Some(entry);
                }
            }
            if best.is_some() {
                break;
            }
        }
        best.map(|(_, _, path)| path.clone())
    }
}

/// Joins `path` onto `base` lexically. `None` when the result leaves the vault, is empty, or
/// holds a character or hidden segment no vault path may have.
fn normalize(base: &str, path: &str) -> Option<String> {
    if path.contains(['\0', '\\', ':']) || base.contains(['\0', '\\', ':']) {
        return None;
    }
    let mut segments: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            name => segments.push(name),
        }
    }
    if segments.iter().any(|segment| segment.starts_with('.')) {
        return None;
    }
    (!segments.is_empty()).then(|| segments.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Files {
        Files::new(
            [
                "Welcome.md",
                "Assets/diagram.png",
                "Assets/My Photo.JPG",
                "Notes/UX/Research/shot.png",
                "Notes/UX/Research/Study.md",
                "Notes/UX/diagram.png",
                "Pictures/deep/er/paper.pdf",
                ".trash/old.png",
                ".app/token.png",
            ]
            .map(str::to_owned),
        )
    }

    #[test]
    fn resolves_relative_to_the_note_folder() {
        let files = files();
        let source = "Notes/UX/Research/Study.md";
        assert_eq!(
            files.resolve(source, "shot.png", "", false).as_deref(),
            Some("Notes/UX/Research/shot.png")
        );
        assert_eq!(
            files
                .resolve(source, "../diagram.png", "", false)
                .as_deref(),
            Some("Notes/UX/diagram.png")
        );
        assert_eq!(
            files.resolve(source, "./shot.png", "", false).as_deref(),
            Some("Notes/UX/Research/shot.png")
        );
    }

    #[test]
    fn resolves_from_the_root_and_the_attachment_folder() {
        let files = files();
        let source = "Notes/UX/Research/Study.md";
        assert_eq!(
            files
                .resolve(source, "/Assets/diagram.png", "", false)
                .as_deref(),
            Some("Assets/diagram.png")
        );
        assert_eq!(
            files
                .resolve(source, "Assets/diagram.png", "", false)
                .as_deref(),
            Some("Assets/diagram.png")
        );
        assert_eq!(
            files
                .resolve(source, "diagram.png", "Assets", false)
                .as_deref(),
            Some("Assets/diagram.png"),
            "the attachment folder is searched after the note folder"
        );
        assert_eq!(files.resolve(source, "paper.pdf", "", false), None);
        assert_eq!(
            files
                .resolve(source, "paper.pdf", "/Pictures/deep/er/", false)
                .as_deref(),
            Some("Pictures/deep/er/paper.pdf")
        );
    }

    #[test]
    fn keeps_spaces_and_matches_names_loosely_only_for_wikilinks() {
        let files = files();
        assert_eq!(
            files
                .resolve("Welcome.md", "Assets/My Photo.JPG", "", false)
                .as_deref(),
            Some("Assets/My Photo.JPG")
        );
        assert_eq!(files.resolve("Welcome.md", "my photo.jpg", "", false), None);
        assert_eq!(
            files
                .resolve("Welcome.md", "my photo.jpg", "", true)
                .as_deref(),
            Some("Assets/My Photo.JPG")
        );
        assert_eq!(
            files
                .resolve("Welcome.md", "er/paper.pdf", "", true)
                .as_deref(),
            Some("Pictures/deep/er/paper.pdf")
        );
        assert_eq!(
            files.resolve("Welcome.md", "Study", "", true).as_deref(),
            Some("Notes/UX/Research/Study.md")
        );
    }

    #[test]
    fn a_loose_match_prefers_the_note_folder_then_attachments_then_the_shortest() {
        let files = files();
        assert_eq!(
            files
                .resolve("Notes/UX/Research/Study.md", "diagram.png", "", true)
                .as_deref(),
            Some("Assets/diagram.png"),
            "no copy next to the note, so the shortest path wins"
        );
        assert_eq!(
            files
                .resolve("Welcome.md", "diagram.png", "Assets", true)
                .as_deref(),
            Some("Assets/diagram.png")
        );
    }

    #[test]
    fn missing_files_do_not_resolve() {
        let files = files();
        assert_eq!(
            files.resolve("Welcome.md", "nope.png", "Assets", true),
            None
        );
        assert_eq!(files.resolve("Welcome.md", "", "", true), None);
        assert_eq!(files.resolve("Welcome.md", "  ", "", true), None);
    }

    #[test]
    fn traversal_and_hidden_targets_never_resolve() {
        let files = files();
        for target in [
            "../diagram.png",
            "../../etc/passwd",
            "Assets/../../Assets/diagram.png",
            "/../Assets/diagram.png",
            "/etc/passwd",
            "C:/Windows/win.ini",
            "Assets\\diagram.png",
            ".trash/old.png",
            "Assets/../.trash/old.png",
            ".app/token.png",
            "file:///etc/passwd",
            "Assets/diagram.png\0.png",
        ] {
            assert_eq!(
                files.resolve("Welcome.md", target, "", true),
                None,
                "{target} must not resolve"
            );
        }
        assert_eq!(
            files.resolve("Welcome.md", "diagram.png", "../..", false),
            None,
            "an attachment folder that leaves the vault is ignored"
        );
        assert_eq!(files.resolve("Welcome.md", "token.png", ".app", true), None);
    }

    #[test]
    fn a_rejected_traversal_does_not_fall_back_to_the_attachment_base() {
        let files = Files::new(["Assets/image.png".to_owned(), "Assets/Sub/a.png".to_owned()]);
        for target in ["../image.png", "../Assets/image.png"] {
            assert_eq!(
                files.resolve("Top.md", target, "Assets/Sub", true),
                None,
                "{target}"
            );
        }
        assert_eq!(
            files
                .resolve("Top.md", "a.png", "Assets/Sub", false)
                .as_deref(),
            Some("Assets/Sub/a.png")
        );
    }

    #[test]
    fn classifies_by_extension() {
        assert_eq!(Kind::of("a/b.PNG"), Kind::Image);
        assert_eq!(Kind::of("a.pdf"), Kind::Pdf);
        assert_eq!(Kind::of("a.wav"), Kind::Audio);
        assert_eq!(Kind::of("a.mp4"), Kind::Video);
        assert_eq!(Kind::of("a.md"), Kind::Note);
        assert_eq!(Kind::of("a.zip"), Kind::Other);
        assert_eq!(Kind::of("noext"), Kind::Other);
    }
}
