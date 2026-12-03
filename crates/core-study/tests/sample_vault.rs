//! The sample vault holds notes, not cards: no note is tagged for cards, extracting finds none and
//! no note changes when missing ids are written.

use std::path::{Path, PathBuf};

use core_study::{extract, insert_missing_ids};
use core_vault::VaultPath;

use std::collections::HashSet;

fn sample_vault() -> Vec<(VaultPath, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault");
    let mut files = tracked_markdown(&root).unwrap_or_else(|| {
        let mut fallback = Vec::new();
        collect_markdown(&root, &mut fallback);
        fallback
    });
    files.sort();
    let mut notes = Vec::new();
    for file in files {
        let relative = file
            .strip_prefix(&root)
            .expect("the fixture is under the root");
        let path = relative.to_string_lossy().replace('\\', "/");
        let source = std::fs::read_to_string(&file).expect("the fixture note is readable");
        notes.push((
            VaultPath::new(&path).expect("the fixture path is valid"),
            source,
        ));
    }
    notes
}

fn tracked_markdown(root: &Path) -> Option<Vec<PathBuf>> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z"])
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    let mut files = Vec::new();
    for entry in output.stdout.split(|&byte| byte == 0) {
        if entry.is_empty() {
            continue;
        }
        let rel = std::str::from_utf8(entry).ok()?;
        let rel_path = Path::new(rel);
        if rel_path.components().any(|component| {
            component
                .as_os_str()
                .to_str()
                .is_some_and(|name| name.starts_with('.'))
        }) {
            continue;
        }
        if rel_path
            .extension()
            .is_some_and(|extension| extension == "md")
        {
            files.push(root.join(rel_path));
        }
    }
    (!files.is_empty()).then_some(files)
}

fn collect_markdown(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("the fixture entry is readable").path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with('.'))
        {
            continue;
        }
        if path.is_dir() {
            collect_markdown(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            files.push(path);
        }
    }
}

#[test]
fn the_sample_vault_has_no_cards() {
    let notes = sample_vault();
    assert!(!notes.is_empty(), "the sample vault contains no notes");

    let mut used = HashSet::new();
    for (path, source) in notes {
        let cards = extract(&source, &path);
        assert!(cards.is_empty(), "{path} yielded {} cards", cards.len());
        let update = insert_missing_ids(&source, &path, &mut used);
        assert_eq!(
            update.source, source,
            "{path} changed when ids were written"
        );
        assert!(update.duplicates.is_empty(), "{path} has duplicate ids");
    }
    assert!(used.is_empty());
}
