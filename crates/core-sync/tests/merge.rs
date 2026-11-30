use std::collections::BTreeSet;

use core_sync::{MergeResult, SyncError, conflict_copy_path, merge3};
use core_vault::VaultPath;

fn path(name: &str) -> VaultPath {
    VaultPath::new(name).expect("valid test path")
}

#[test]
fn an_unchanged_side_returns_the_other() {
    assert_eq!(
        merge3("base\n", "base\n", "theirs\n"),
        MergeResult::Merged("theirs\n".to_owned())
    );
    assert_eq!(
        merge3("base\n", "ours\n", "base\n"),
        MergeResult::Merged("ours\n".to_owned())
    );
    assert_eq!(
        merge3("base\n", "same\n", "same\n"),
        MergeResult::Merged("same\n".to_owned())
    );
}

#[test]
fn merges_edits_to_different_lines() {
    let base = "one\ntwo\nthree\nfour\nfive\n";
    let ours = "one\nTWO\nthree\nfour\nfive\n";
    let theirs = "one\ntwo\nthree\nFOUR\nfive\n";

    assert_eq!(
        merge3(base, ours, theirs),
        MergeResult::Merged("one\nTWO\nthree\nFOUR\nfive\n".to_owned())
    );
}

#[test]
fn merges_an_edit_with_an_appended_line() {
    let base = "one\ntwo\nthree\n";
    let ours = "one\nTWO\nthree\n";
    let theirs = "one\ntwo\nthree\nfour\n";

    assert_eq!(
        merge3(base, ours, theirs),
        MergeResult::Merged("one\nTWO\nthree\nfour\n".to_owned())
    );
}

#[test]
fn reports_overlapping_edits_as_a_conflict() {
    assert_eq!(
        merge3("line\n", "ours\n", "theirs\n"),
        MergeResult::Conflict
    );
    // Adjacent changed lines form one conflict region in a line-based diff3, like git.
    assert_eq!(
        merge3(
            "one\ntwo\nthree\n",
            "one\nOURS\nthree\n",
            "one\ntwo\nTHEIRS\n"
        ),
        MergeResult::Conflict
    );
    // Different insertions at the same point conflict too.
    assert_eq!(merge3("", "ours\n", "theirs\n"), MergeResult::Conflict);
}

#[test]
fn keeps_a_missing_final_newline_from_the_result() {
    let base = "one\ntwo\nthree\nfour";
    let ours = "ONE\ntwo\nthree\nfour";
    let theirs = "one\ntwo\nthree\nFOUR";

    assert_eq!(
        merge3(base, ours, theirs),
        MergeResult::Merged("ONE\ntwo\nthree\nFOUR".to_owned())
    );
}

#[test]
fn names_a_conflict_copy_next_to_the_note() {
    let note = path("notes/Plan.md");

    assert_eq!(
        conflict_copy_path(&note, "2026-11-29", &BTreeSet::new())
            .unwrap()
            .as_str(),
        "notes/Plan (conflict 2026-11-29).md"
    );
}

#[test]
fn conflict_copy_keeps_the_extension_and_folder() {
    let cases = [
        ("note.md", "note (conflict 2026-11-29).md"),
        ("notes/note.md", "notes/note (conflict 2026-11-29).md"),
        ("notes/plan.v2.md", "notes/plan.v2 (conflict 2026-11-29).md"),
        ("notes/README", "notes/README (conflict 2026-11-29)"),
        (".notes", ".notes (conflict 2026-11-29)"),
    ];

    for (original, expected) in cases {
        let copy = conflict_copy_path(&path(original), "2026-11-29", &BTreeSet::new()).unwrap();
        assert_eq!(copy.as_str(), expected, "copy of {original}");
    }
}

#[test]
fn conflict_copy_adds_a_numeric_suffix_on_collision() {
    let note = path("note.md");
    let first = path("note (conflict 2026-11-29).md");
    let second = path("note (conflict 2026-11-29 2).md");
    let third = path("note (conflict 2026-11-29 3).md");

    let taken = BTreeSet::from([first.clone()]);
    assert_eq!(
        conflict_copy_path(&note, "2026-11-29", &taken).unwrap(),
        second
    );

    let taken = BTreeSet::from([first, second]);
    assert_eq!(
        conflict_copy_path(&note, "2026-11-29", &taken).unwrap(),
        third
    );
}

#[test]
fn conflict_copy_skips_a_case_alias() {
    let note = path("note.md");
    let taken = BTreeSet::from([path("NOTE (CONFLICT 2026-11-29).MD")]);

    assert_eq!(
        conflict_copy_path(&note, "2026-11-29", &taken)
            .unwrap()
            .as_str(),
        "note (conflict 2026-11-29 2).md"
    );
}

#[test]
fn conflict_copy_skips_a_directory_that_uses_the_name() {
    let note = path("note.md");
    let taken = BTreeSet::from([path("note (conflict 2026-11-29).md/inside.md")]);

    assert_eq!(
        conflict_copy_path(&note, "2026-11-29", &taken)
            .unwrap()
            .as_str(),
        "note (conflict 2026-11-29 2).md"
    );
}

#[test]
fn conflict_copy_refuses_a_parent_that_is_a_file() {
    let note = path("notes/note.md");
    let taken = BTreeSet::from([path("notes")]);

    let error = conflict_copy_path(&note, "2026-11-29", &taken)
        .expect_err("no name below a file can be used");
    assert!(
        matches!(error, SyncError::ConflictCopyUnavailable { .. }),
        "{error}"
    );
}

#[test]
fn conflict_copy_refuses_a_case_aliased_parent() {
    let note = path("Notes/note.md");
    let taken = BTreeSet::from([path("notes/other.md")]);

    let error = conflict_copy_path(&note, "2026-11-29", &taken)
        .expect_err("the parent directory is known under another spelling");
    assert!(
        matches!(error, SyncError::ConflictCopyUnavailable { .. }),
        "{error}"
    );
}

#[test]
fn conflict_copy_skips_a_normalization_alias() {
    let note = path("Caf\u{e9}.md");
    let taken = BTreeSet::from([path("Cafe\u{301} (conflict 2026-11-29).md")]);

    assert_eq!(
        conflict_copy_path(&note, "2026-11-29", &taken)
            .unwrap()
            .as_str(),
        "Caf\u{e9} (conflict 2026-11-29 2).md"
    );
}

#[test]
fn conflict_copy_rejects_a_date_with_a_forbidden_character() {
    let error = conflict_copy_path(&path("note.md"), "2026-11-29 19:50", &BTreeSet::new())
        .expect_err("a colon is not allowed in a vault path");

    assert!(matches!(error, SyncError::InvalidPath(_)), "{error}");
}
