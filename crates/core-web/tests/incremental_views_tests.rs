//! Equivalence tests for the incremental derived views.
//!
//! A normal save or delete updates the views of one path instead of rebuilding the vault. These
//! tests check that the result is indistinguishable from the full rebuild a fresh store performs
//! over the same files, and that card ids stay unique and do not move between cards.

use std::collections::{BTreeMap, HashSet};

use core_index::Index;
use core_review::{EXAMS_PATH, Exam, REVIEWS_PATH, Rating, Record, ReviewLog, Subject, parse_date};
use core_study::{extract, insert_missing_ids};
use core_vault::VaultPath;
use core_web::{CacheBackend, MemoryCache, WebVaultStore};
use time::OffsetDateTime;

fn path(raw: &str) -> VaultPath {
    VaultPath::new(raw).unwrap()
}

/// A store warmed from a cache that holds `files`, exactly like a reload in the browser.
fn seeded(files: &[(&str, Vec<u8>)]) -> WebVaultStore<MemoryCache> {
    let cache = MemoryCache::new();
    pollster::block_on(async {
        for (raw, bytes) in files {
            cache.put_file(raw, bytes).await.unwrap();
        }
    });
    let mut store = WebVaultStore::new(cache);
    let connected = pollster::block_on(store.load_from_cache()).unwrap();
    assert!(!connected, "the synthetic vault has no session");
    store
}

/// A fresh store over the same bytes: the reference full rebuild.
fn reloaded(files: &BTreeMap<String, Vec<u8>>) -> WebVaultStore<MemoryCache> {
    let snapshot: Vec<(&str, Vec<u8>)> = files
        .iter()
        .map(|(raw, bytes)| (raw.as_str(), bytes.clone()))
        .collect();
    seeded(&snapshot)
}

/// Everything the views are made of. `Index` has no `PartialEq`, so its records and link lookups
/// are compared through their debug form.
fn assert_same_views(left: &WebVaultStore<MemoryCache>, right: &WebVaultStore<MemoryCache>) {
    assert_eq!(left.files, right.files, "the file map matches");
    assert_eq!(left.tree, right.tree, "the explorer tree matches");
    assert_eq!(
        left.vault_cards.all(),
        right.vault_cards.all(),
        "the cards match"
    );
    assert_eq!(
        left.review_records, right.review_records,
        "the review records match"
    );
    assert_eq!(left.exams, right.exams, "the exams match");
    assert_eq!(
        index_fingerprint(&left.index),
        index_fingerprint(&right.index),
        "the index records, links and backlinks match"
    );
}

fn index_fingerprint(index: &Index) -> Vec<String> {
    let mut out: Vec<String> = index.notes().map(|note| format!("{note:?}")).collect();
    out.push(format!("{:?}", index.unresolved_links()));
    for note in index.paths() {
        out.push(format!("{} {:?}", note.as_str(), index.backlinks(note)));
    }
    out
}

fn review_log() -> String {
    let mut log = ReviewLog::new();
    let base = OffsetDateTime::from_unix_timestamp(1_780_000_000).unwrap();
    for (index, card) in ["Notes/Alpha.md#^c-aaaa", "Notes/Beta.md#^c-bbbb"]
        .into_iter()
        .enumerate()
    {
        let record = Record::new(
            card,
            base + time::Duration::minutes(index as i64 * 60),
            Rating::Good,
            "web",
            format!("{index:032x}"),
        )
        .unwrap();
        log.push(record).unwrap();
    }
    log.to_jsonl()
}

fn exam() -> String {
    let exam = Exam {
        id: "e1".to_owned(),
        name: "Midterm".to_owned(),
        date: parse_date("2026-03-14").unwrap(),
        subject: Subject::parse("Notes/"),
        priority_notes: vec!["Notes/Alpha.md".to_owned()],
    };
    format!("{}\n", exam.to_jsonl())
}

/// A vault with ids already written, a note whose card still lacks one, links, aliases, tags, a
/// review log, an exam, and a non-Markdown file.
fn fixture() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (
            "Notes/Alpha.md",
            concat!(
                "---\n",
                "tags: [project, flashcards]\n",
                "aliases: [First]\n",
                "---\n\n",
                "# Alpha\n\n",
                "Links to [[Scratch]] and [[Beta]].\n\n",
                "What is alpha? :: The first letter ^c-aaaa\n",
            )
            .as_bytes()
            .to_vec(),
        ),
        (
            "Notes/Beta.md",
            concat!(
                "#flashcards\n\n",
                "# Beta\n\n",
                "Beta links back to [[Alpha]] and [[First]].\n\n",
                "What is beta? :: The second letter\n",
            )
            .as_bytes()
            .to_vec(),
        ),
        (
            "Notes/Gamma.md",
            b"# Gamma\n\nSee [[First]] and #gamma.\n".to_vec(),
        ),
        (
            "Inbox/Scratch.md",
            b"# Scratch\n\nA short note that links to [[Alpha]].\n".to_vec(),
        ),
        ("Solo/Only.md", b"# Only\n\nLives alone.\n".to_vec()),
        (REVIEWS_PATH, review_log().into_bytes()),
        (EXAMS_PATH, exam().into_bytes()),
        ("assets/pic.png", b"\x89PNG\r\n".to_vec()),
    ]
}

#[test]
fn saving_a_note_matches_a_full_rebuild() {
    let mut store = seeded(&fixture());
    let beta = path("Notes/Beta.md");
    let beta_id = store.vault_cards.in_note(&beta)[0].id.clone().unwrap();
    let alpha_before = store.files["Notes/Alpha.md"].clone();

    let draft = concat!(
        "---\n",
        "tags: [project, edited, flashcards]\n",
        "aliases: [Scratchpad]\n",
        "---\n\n",
        "# Scratch\n\n",
        "The edited note links to [[Beta]] and [[Gamma]].\n\n",
        "New question :: New answer\n",
    );
    pollster::block_on(store.save_note(&path("Inbox/Scratch.md"), draft)).unwrap();

    let saved = String::from_utf8(store.files["Inbox/Scratch.md"].clone()).unwrap();
    assert!(
        saved.contains("New question :: New answer ^c-"),
        "the new card got an id: {saved}"
    );
    assert_eq!(
        store.vault_cards.in_note(&path("Notes/Alpha.md"))[0]
            .id
            .as_deref(),
        Some("c-aaaa"),
        "an existing id is untouched"
    );
    assert_eq!(
        store.files["Notes/Alpha.md"], alpha_before,
        "another note is never rewritten"
    );
    assert!(
        store
            .vault_cards
            .ids()
            .contains(&format!("Notes/Beta.md#^{beta_id}")),
        "the id assigned while loading survives the save"
    );
    let ids: Vec<String> = store
        .vault_cards
        .all()
        .iter()
        .filter_map(|card| card.id.clone())
        .collect();
    assert_eq!(
        ids.iter().collect::<HashSet<_>>().len(),
        ids.len(),
        "ids stay unique across the vault"
    );
    assert_eq!(
        store
            .index
            .note(&path("Inbox/Scratch.md"))
            .unwrap()
            .links
            .len(),
        2,
        "the edited note's links are indexed"
    );

    let rebuilt = reloaded(&store.files);
    assert_same_views(&store, &rebuilt);
    assert_eq!(
        pollster::block_on(store.cache.get_file("Inbox/Scratch.md"))
            .unwrap()
            .as_deref(),
        Some(saved.as_bytes()),
        "the annotated note is what the cache holds"
    );

    let mut dirty: Vec<&str> = store.dirty_paths().iter().map(String::as_str).collect();
    dirty.sort();
    assert_eq!(
        dirty,
        ["Inbox/Scratch.md", "Notes/Beta.md"],
        "only the edited note and the repaired note are queued"
    );
}

#[test]
fn saving_a_note_keeps_its_card_ids_and_does_not_rewrite_it() {
    let mut store = seeded(&fixture());
    let alpha = path("Notes/Alpha.md");
    let keys: Vec<String> = store
        .vault_cards
        .in_note(&alpha)
        .iter()
        .filter_map(|card| card.key())
        .collect();
    assert_eq!(keys.len(), 1);
    let draft = concat!(
        "---\n",
        "tags: [project, flashcards]\n",
        "aliases: [First]\n",
        "---\n\n",
        "# Alpha\n\n",
        "Reworded body, same card.\n\n",
        "What is alpha? :: The first letter ^c-aaaa\n",
    );

    pollster::block_on(store.save_note(&alpha, draft)).unwrap();

    assert_eq!(
        String::from_utf8(store.files[alpha.as_str()].clone()).unwrap(),
        draft,
        "a note whose cards carry ids is stored byte for byte"
    );
    let saved_keys: Vec<String> = store
        .vault_cards
        .in_note(&alpha)
        .iter()
        .filter_map(|card| card.key())
        .collect();
    assert_eq!(saved_keys, keys, "the card keeps its review history");
    assert_same_views(&store, &reloaded(&store.files));
}

#[test]
fn a_new_card_never_takes_an_id_the_note_freed() {
    let note = path("Notes/Reuse.md");
    let new_card = "#flashcards\n\nQuestion NEW :: Answer NEW\n";
    let mut scratch = HashSet::new();
    let generated = insert_missing_ids(new_card, &note, &mut scratch).source;
    let freed = extract(&generated, &note)[0].id.clone().unwrap();

    let old_note = format!("#flashcards\n\nOld question :: Old answer ^{freed}\n");
    let files = [
        ("Notes/Reuse.md", old_note.into_bytes()),
        (
            "Notes/Stable.md",
            b"#flashcards\n\nAnother question :: Another answer ^c-9999\n".to_vec(),
        ),
    ];
    let mut store = seeded(&files);
    assert_eq!(
        store.vault_cards.in_note(&note)[0].id.as_deref(),
        Some(freed.as_str())
    );

    pollster::block_on(store.save_note(&note, new_card)).unwrap();

    let cards = store.vault_cards.in_note(&note);
    assert_eq!(cards.len(), 1);
    let id = cards[0].id.clone().unwrap();
    assert_ne!(
        id, freed,
        "the id of the deleted card stays reserved, so the new card cannot inherit its history"
    );
    assert!(
        store
            .vault_cards
            .all()
            .iter()
            .all(|card| card.id.as_deref() != Some(freed.as_str())),
        "no card in the vault claims the freed id"
    );
    assert_same_views(&store, &reloaded(&store.files));
}

#[test]
fn deleting_a_note_matches_a_full_rebuild() {
    let mut store = seeded(&fixture());
    let solo = path("Solo/Only.md");
    let alpha_keys: Vec<String> = store
        .vault_cards
        .in_note(&path("Notes/Alpha.md"))
        .iter()
        .filter_map(|card| card.key())
        .collect();
    assert!(store.index.contains(&solo));

    pollster::block_on(store.delete_note(&solo)).unwrap();

    assert!(!store.files.contains_key(solo.as_str()));
    assert!(!store.index.contains(&solo));
    assert!(store.vault_cards.in_note(&solo).is_empty());
    assert!(
        store
            .tree
            .children()
            .iter()
            .all(|node| node.path.as_str() != "Solo"),
        "the emptied folder leaves the tree"
    );
    assert!(store.deleted_paths().contains(solo.as_str()));
    assert!(
        pollster::block_on(store.cache.get_file(solo.as_str()))
            .unwrap()
            .is_none(),
        "the cache drops the deleted note"
    );
    assert!(
        alpha_keys
            .iter()
            .all(|key| store.vault_cards.ids().contains(key)),
        "the other notes keep their cards"
    );
    assert_same_views(&store, &reloaded(&store.files));
}

#[test]
fn deleting_a_card_note_drops_only_its_cards() {
    let mut store = seeded(&fixture());
    let beta = path("Notes/Beta.md");
    let alpha = path("Notes/Alpha.md");
    let beta_keys: Vec<String> = store
        .vault_cards
        .in_note(&beta)
        .iter()
        .filter_map(|card| card.key())
        .collect();
    assert!(!beta_keys.is_empty());

    pollster::block_on(store.delete_note(&beta)).unwrap();

    let ids = store.vault_cards.ids();
    assert!(beta_keys.iter().all(|key| !ids.contains(key)));
    assert_eq!(
        store.vault_cards.len(),
        1,
        "only the other note's card remains"
    );
    assert_eq!(
        store.index.quick_switch("First", 1)[0].path,
        alpha,
        "the alias of another note still finds it after the deletion"
    );
    assert_same_views(&store, &reloaded(&store.files));
}

#[test]
fn replacing_a_study_log_refreshes_its_parsed_records() {
    let mut store = seeded(&fixture());
    let (mut log, _) = ReviewLog::parse(&review_log());
    log.push(
        Record::new(
            "Notes/Alpha.md#^c-aaaa",
            OffsetDateTime::from_unix_timestamp(1_780_100_000).unwrap(),
            Rating::Easy,
            "web",
            "f".repeat(32),
        )
        .unwrap(),
    )
    .unwrap();
    pollster::block_on(store.save_note(&path(REVIEWS_PATH), &log.to_jsonl())).unwrap();
    assert_eq!(store.review_records.len(), 3, "the log is re-parsed");

    pollster::block_on(store.save_note(&path(EXAMS_PATH), "")).unwrap();
    assert!(store.exams.is_empty(), "the exam file is re-parsed");
    assert_same_views(&store, &reloaded(&store.files));
}

#[test]
fn deleting_a_study_log_clears_its_parsed_records() {
    let mut store = seeded(&fixture());
    assert_eq!(store.review_records.len(), 2);
    assert_eq!(store.exams.len(), 1);

    pollster::block_on(store.delete_note(&path(REVIEWS_PATH))).unwrap();
    assert!(store.review_records.is_empty());
    assert_eq!(store.exams.len(), 1, "the other study file is untouched");
    assert_same_views(&store, &reloaded(&store.files));
}

#[test]
fn a_warm_start_annotates_cards_once_and_keeps_their_ids() {
    // A cache whose cards carry no id: the cold path writes one id per card, and the next cold
    // start over those bytes keeps exactly the ids the first one assigned.
    let files = [
        (
            "Notes/Alpha.md",
            b"#flashcards\n\nFirst question :: First answer\n".to_vec(),
        ),
        (
            "Notes/Beta.md",
            b"#flashcards\n\nSecond question :: Second answer\n".to_vec(),
        ),
    ];
    let first = seeded(&files);
    let ids = first.vault_cards.ids();
    assert_eq!(ids.len(), 2);
    assert!(
        first.dirty_paths().contains("Notes/Alpha.md"),
        "the annotated note is queued for the next push"
    );

    let annotated: Vec<(&str, Vec<u8>)> = first
        .files
        .iter()
        .map(|(raw, bytes)| (raw.as_str(), bytes.clone()))
        .collect();
    let second = seeded(&annotated);
    assert_eq!(second.vault_cards.ids(), ids, "the ids are stable");
    assert!(
        second.dirty_paths().is_empty(),
        "a vault whose cards all carry ids has nothing to push"
    );
    assert_same_views(&first, &second);
}

#[test]
fn a_review_is_appended_in_canonical_order_without_touching_the_notes() {
    let mut store = seeded(&fixture());
    let alpha = path("Notes/Alpha.md");
    let note_before = store.files[alpha.as_str()].clone();
    let revision_before = store.content_revision();

    let later = OffsetDateTime::from_unix_timestamp(1_780_200_000).unwrap();
    let earlier = later - time::Duration::hours(6);
    pollster::block_on(store.record_review("Notes/Alpha.md#^c-aaaa", Rating::Good, later)).unwrap();
    pollster::block_on(store.record_review("Notes/Beta.md#^c-bbbb", Rating::Easy, earlier))
        .unwrap();

    assert_eq!(
        store.content_revision(),
        revision_before,
        "a rating does not republish the notes"
    );
    assert_eq!(store.files[alpha.as_str()], note_before, "no note changed");
    assert_eq!(store.review_records.len(), 4, "the records include both");

    let written = String::from_utf8(store.files[REVIEWS_PATH].clone()).unwrap();
    let stamps: Vec<&str> = written
        .lines()
        .map(|line| {
            line.split("\"ts\":\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
        })
        .collect();
    let mut sorted = stamps.clone();
    sorted.sort();
    assert_eq!(stamps, sorted, "the log stays in canonical order");
    assert_eq!(
        pollster::block_on(store.cache.get_file(REVIEWS_PATH))
            .unwrap()
            .map(|bytes| String::from_utf8(bytes).unwrap()),
        Some(written.clone()),
        "the cache holds the same log the store reads"
    );

    assert_same_views(&store, &reloaded(&store.files));
}

#[test]
fn advancing_the_study_history_matches_a_rebuild() {
    // A rating advances the cached history by one card; a rating whose clock moved backwards
    // invalidates it. Either way the study views must match a history rebuilt from the log.
    let mut store = seeded(&fixture());
    let today = parse_date("2026-06-01").unwrap();
    let rebuilt = |store: &WebVaultStore<MemoryCache>| {
        let fresh = reloaded(&store.files);
        core_web::study_snapshot(&fresh, today)
    };
    let at = |offset: i64| OffsetDateTime::from_unix_timestamp(1_780_300_000 + offset).unwrap();

    let first = core_web::study_snapshot(&store, today);
    assert_eq!(first, rebuilt(&store), "the first build matches a rebuild");

    pollster::block_on(store.record_review("Notes/Alpha.md#^c-aaaa", Rating::Good, at(0))).unwrap();
    pollster::block_on(store.record_review("Notes/Beta.md#^c-bbbb", Rating::Easy, at(60))).unwrap();
    let advanced = core_web::study_snapshot(&store, today);
    assert_eq!(
        advanced,
        rebuilt(&store),
        "reviews newer than the log advance the cached history"
    );
    assert_ne!(advanced, first, "the reviews changed the study state");

    // A review that belongs earlier in the log cannot be appended, so the cache starts over.
    pollster::block_on(store.record_review("Notes/Alpha.md#^c-aaaa", Rating::Again, at(-3600)))
        .unwrap();
    assert_eq!(
        core_web::study_snapshot(&store, today),
        rebuilt(&store),
        "an out-of-order review still matches a rebuild"
    );
}

#[test]
fn a_newer_review_appends_one_line_and_rewrites_nothing() {
    // A rating newer than the whole log must not parse and rewrite the history: the earlier bytes
    // stay byte for byte and the new line lands at the end.
    let mut store = seeded(&fixture());
    let before = store.files[REVIEWS_PATH].clone();
    let at = OffsetDateTime::from_unix_timestamp(1_780_400_000).unwrap();

    pollster::block_on(store.record_review("Notes/Alpha.md#^c-aaaa", Rating::Good, at)).unwrap();

    let after = store.files[REVIEWS_PATH].clone();
    assert!(
        after.starts_with(&before),
        "the history that was already cached is untouched"
    );
    let appended = String::from_utf8(after[before.len()..].to_vec()).unwrap();
    assert_eq!(appended.lines().count(), 1, "exactly one line was added");
    assert!(appended.contains("\"Notes/Alpha.md#^c-aaaa\""));

    // The stored log is what the store reads back, and a reload agrees with it.
    assert_eq!(
        pollster::block_on(store.cache.get_file(REVIEWS_PATH))
            .unwrap()
            .as_deref(),
        Some(after.as_slice())
    );
    assert_same_views(&store, &reloaded(&store.files));
}

#[test]
fn the_cached_files_are_listable_before_the_views_are_built() {
    let files = fixture();
    let cache = MemoryCache::new();
    pollster::block_on(async {
        for (raw, bytes) in &files {
            cache.put_file(raw, bytes).await.unwrap();
        }
    });

    let mut split = WebVaultStore::new(cache);
    let connected = pollster::block_on(split.load_cached_vault()).unwrap();
    assert!(!connected, "the synthetic vault has no session");
    assert_eq!(
        split.files.len(),
        files.len(),
        "every cached file is restored"
    );
    assert!(
        !split.tree.children().is_empty(),
        "the explorer can paint the list before any note is parsed"
    );
    assert!(
        !split.index.is_empty(),
        "the first frame carries the prefix that keeps the list out of its empty state"
    );
    assert!(
        split.index.len() <= split.files.len(),
        "the prefix never holds more notes than the vault"
    );

    pollster::block_on(split.build_derived_views()).unwrap();

    assert!(!split.index.is_empty(), "the index is built");
    assert!(!split.vault_cards.is_empty(), "the cards are extracted");
    assert_eq!(
        split.vault_cards.ids().len(),
        split.vault_cards.len(),
        "every card got an id"
    );
    assert_eq!(
        split.index.notes().count(),
        files.iter().filter(|(raw, _)| raw.ends_with(".md")).count(),
        "every Markdown file is indexed"
    );
    assert_same_views(&split, &reloaded(&split.files));
}
