//! The sample vault holds notes, not cards: no note is tagged for cards, extracting finds none and
//! no note changes when missing ids are written.

use std::path::{Path, PathBuf};

use core_study::{extract, insert_missing_ids};
use core_vault::VaultPath;

use std::collections::HashSet;

fn sample_vault() -> Vec<(VaultPath, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault");
    let mut files = Vec::new();
    collect_markdown(&root, &mut files);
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
    assert_eq!(notes.len(), 32);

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
