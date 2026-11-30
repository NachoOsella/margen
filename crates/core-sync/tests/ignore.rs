use core_sync::{SYNCIGNORE_PATH, SyncIgnore};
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

    // Reserved trees match without ASCII case in both directions.
    assert!(ignore.is_file_ignored(&path(".APP/LOCAL/sync-state.json")));
    assert!(ignore.is_file_ignored(&path(".App/Cache/blob")));
    assert!(ignore.is_ignored(&path(".aPp/LoCaL"), true));
    assert!(!ignore.is_file_ignored(&path(".app/locality/note.md")));
    assert!(!ignore.is_file_ignored(&path(".application/local/note.md")));

    // Repository and trash components are reserved at any depth, ignoring ASCII case.
    assert!(ignore.is_file_ignored(&path(".git/config")));
    assert!(ignore.is_file_ignored(&path(".GIT/HEAD")));
    assert!(ignore.is_file_ignored(&path("notes/.git/config")));
    assert!(ignore.is_file_ignored(&path(".trash/2026/note.md")));
    assert!(ignore.is_file_ignored(&path("notes/.Trash/note.md")));
    assert!(!ignore.is_file_ignored(&path(".gitignore")));
    assert!(!ignore.is_file_ignored(&path("notes/.gitkeep")));
    assert!(!ignore.is_file_ignored(&path(".trashy/note.md")));
    assert_eq!(SYNCIGNORE_PATH, ".syncignore");

    assert!(ignore.warnings().is_empty());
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
    let ignore =
        SyncIgnore::parse("!.APP/LOCAL/**\n!.app/Cache/**\n!.git/**\n!.TRASH/**\n").unwrap();

    assert!(ignore.is_file_ignored(&path(".app/local/sync-state.json")));
    assert!(ignore.is_file_ignored(&path(".app/cache/blob")));
    assert!(ignore.is_file_ignored(&path(".APP/LOCAL/sync-state.json")));
    assert!(ignore.is_file_ignored(&path(".App/Cache/blob")));
    assert!(ignore.is_file_ignored(&path(".git/config")));
    assert!(ignore.is_file_ignored(&path("notes/.GIT/config")));
    assert!(ignore.is_file_ignored(&path(".trash/note.md")));
    assert!(ignore.is_file_ignored(&path("notes/.Trash/note.md")));
}

#[test]
fn strips_a_leading_utf8_bom() {
    let ignore = SyncIgnore::parse("\u{feff}private.md\n").unwrap();
    assert!(ignore.is_file_ignored(&path("private.md")));
    assert!(ignore.warnings().is_empty());

    let ignore = SyncIgnore::parse("\u{feff}*.md\n!keep.md\n").unwrap();
    assert!(ignore.is_file_ignored(&path("other.md")));
    assert!(!ignore.is_file_ignored(&path("keep.md")));
    assert!(ignore.warnings().is_empty());
}

#[test]
fn braces_are_literal_like_git() {
    // `git check-ignore` treats braces literally: only the braced name matches, not an
    // alternation of `draftold.md` and `draftnew.md`.
    let ignore = SyncIgnore::parse("draft{old,new}.md\n").unwrap();
    assert!(ignore.is_file_ignored(&path("draft{old,new}.md")));
    assert!(!ignore.is_file_ignored(&path("draftold.md")));
    assert!(!ignore.is_file_ignored(&path("draftnew.md")));
    assert!(!ignore.is_file_ignored(&path("draft.md")));

    // An already escaped brace is still a literal brace.
    let ignore = SyncIgnore::parse("draft\\{old\\}.md\n").unwrap();
    assert!(ignore.is_file_ignored(&path("draft{old}.md")));
}

#[test]
fn a_malformed_re_include_is_skipped_with_a_warning() {
    // Git ignores a malformed rule. It must not re-include a file that `*` excludes.
    let ignore = SyncIgnore::parse("*\n!private[.md\n").unwrap();

    assert!(ignore.is_file_ignored(&path("private[.md")));
    assert_eq!(ignore.warnings().len(), 1);
    assert_eq!(ignore.warnings()[0].line, "!private[.md");
    assert!(!ignore.warnings()[0].detail.is_empty());
}

#[test]
fn a_malformed_pattern_does_not_disable_the_other_rules() {
    let ignore = SyncIgnore::parse("a\\\n*.tmp\n").unwrap();

    assert!(ignore.is_file_ignored(&path("draft.tmp")));
    assert_eq!(ignore.warnings().len(), 1);
    assert_eq!(ignore.warnings()[0].line, "a\\");
}

#[test]
fn a_nested_vaults_reserved_folders_never_sync() {
    let ignore = SyncIgnore::empty();
    assert!(ignore.is_file_ignored(&path("inner/.app/local/github.toml")));
    assert!(ignore.is_file_ignored(&path("a/b/.APP/Local/sync-state.json")));
    assert!(ignore.is_file_ignored(&path("inner/.app/cache/blob")));
    assert!(!ignore.is_file_ignored(&path("inner/.app/settings.toml")));
    assert!(!ignore.is_file_ignored(&path("inner/app/local/note.md")));
}
