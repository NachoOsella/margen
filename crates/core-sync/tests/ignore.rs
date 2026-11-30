use core_sync::{SYNCIGNORE_PATH, SyncError, SyncIgnore};
use core_vault::VaultPath;

fn path(name: &str) -> VaultPath {
    VaultPath::new(name).expect("valid test path")
}

#[test]
fn empty_rules_only_ignore_the_reserved_trees() {
    let ignore = SyncIgnore::empty();

    assert!(!ignore.is_file_ignored(&path("Notes/Today.md")));
    assert!(!ignore.is_file_ignored(&path(".app/settings.toml")));
    assert!(ignore.is_file_ignored(&path(".app/local/sync-state.json")));
    assert!(ignore.is_file_ignored(&path(".app/cache/blob")));
    assert!(ignore.is_file_ignored(&path(".app/cache/deep/blob")));
    assert!(ignore.is_ignored(&path(".app/local"), true));
    assert!(ignore.is_ignored(&path(".app/cache"), true));
    assert_eq!(SYNCIGNORE_PATH, ".syncignore");
}

#[test]
fn reads_gitignore_patterns() {
    let ignore = SyncIgnore::parse(
        r#"
# Build output and temporary files.
*.tmp
!keep.tmp
/root-only.md
/docs/
"#,
    )
    .unwrap();

    assert!(ignore.is_file_ignored(&path("draft.tmp")));
    assert!(ignore.is_file_ignored(&path("notes/draft.tmp")));
    assert!(!ignore.is_file_ignored(&path("keep.tmp")));
    assert!(!ignore.is_file_ignored(&path("notes/keep.tmp")));

    assert!(ignore.is_file_ignored(&path("root-only.md")));
    assert!(!ignore.is_file_ignored(&path("notes/root-only.md")));

    assert!(ignore.is_file_ignored(&path("docs/page.md")));
    assert!(ignore.is_ignored(&path("docs"), true));
    assert!(!ignore.is_ignored(&path("notes/docs"), true));
    assert!(!ignore.is_file_ignored(&path("notes/docs/page.md")));
}

#[test]
fn an_excluded_directory_cannot_re_include_a_child() {
    let ignore = SyncIgnore::parse("build/\n!build/keep.md\n").unwrap();

    assert!(ignore.is_ignored(&path("build"), true));
    assert!(ignore.is_file_ignored(&path("build/keep.md")));
    assert!(ignore.is_file_ignored(&path("build/other.md")));
}

#[test]
fn re_including_the_directory_allows_a_child() {
    let ignore = SyncIgnore::parse("build/\n!build/\nbuild/*\n!build/keep.md\n").unwrap();

    assert!(!ignore.is_ignored(&path("build"), true));
    assert!(!ignore.is_file_ignored(&path("build/keep.md")));
    assert!(ignore.is_file_ignored(&path("build/other.md")));
}

#[test]
fn reserved_trees_cannot_be_reincluded() {
    let ignore = SyncIgnore::parse("!.app/local/**\n!.app/cache/**\n").unwrap();

    assert!(ignore.is_file_ignored(&path(".app/local/sync-state.json")));
    assert!(ignore.is_file_ignored(&path(".app/cache/blob")));
}

#[test]
fn rejects_an_invalid_pattern() {
    let error = SyncIgnore::parse("a{b").expect_err("the alternate group is unclosed");
    match error {
        SyncError::Ignore {
            line: Some(line), ..
        } => assert_eq!(line, "a{b"),
        other => panic!("expected an ignore error, got {other}"),
    }
}
