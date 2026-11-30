use core_sync::commit_message;

#[test]
fn formats_the_batch_commit() {
    assert_eq!(
        commit_message(12, "notebook", "2026-11-29 19:50"),
        "sync: 12 notes · notebook · 2026-11-29 19:50"
    );
}

#[test]
fn uses_the_singular_for_one_note() {
    assert_eq!(
        commit_message(1, "phone", "2026-11-29 19:50"),
        "sync: 1 note · phone · 2026-11-29 19:50"
    );
}

#[test]
fn uses_the_plural_for_zero_notes() {
    assert_eq!(
        commit_message(0, "desktop", "2026-11-29 19:50"),
        "sync: 0 notes · desktop · 2026-11-29 19:50"
    );
}
