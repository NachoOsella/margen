//! Synthetic benchmark for the interactions the PRD budgets at 50 ms.
//!
//! Run it in release mode; the debug profile says nothing about the target:
//!
//! ```sh
//! cargo test -p core-index --release --test benchmark -- --ignored --nocapture
//! ```
//!
//! The vault is generated in memory: 10,000 notes of about 50 MB in total, with frontmatter
//! aliases, nested tags and links that resolve. Each query runs 20 times; the test prints the
//! median and p95 and asserts p95 under the budget.

use std::time::{Duration, Instant};

use core_index::{Index, SearchSession};
use core_vault::VaultPath;

const NOTES: usize = 10_000;
const PARAGRAPHS: usize = 20;
const RUNS: usize = 20;
const TARGET: Duration = Duration::from_millis(50);

fn note_source(number: usize) -> String {
    let mut source = String::with_capacity(5_000);
    source.push_str("---\n");
    source.push_str(&format!(
        "aliases: [\"local models {number}\", \"privacy note {number}\"]\n"
    ));
    source.push_str(&format!("tags: [generated, area/block-{}]\n", number % 10));
    source.push_str("---\n\n");
    source.push_str(&format!("# Synthetic note {number}\n\n"));
    for paragraph in 0..PARAGRAPHS {
        source.push_str(&format!(
            "Paragraph {paragraph} of note {number} discusses local models, privacy and latency for \
             note-taking. The quick brown fox jumps over the lazy dog while the vault keeps \
             growing and the reading queue stays full of sources to revisit. See [[{:05}]] for \
             the next entry.\n\n",
            (number + paragraph + 1) % NOTES
        ));
    }
    source
}

fn measure<T>(mut run: impl FnMut() -> T) -> (Duration, Duration, T) {
    let mut samples = Vec::with_capacity(RUNS);
    let mut last = None;
    for _ in 0..RUNS {
        let start = Instant::now();
        let value = run();
        samples.push(start.elapsed());
        last = Some(value);
    }
    samples.sort();
    (
        percentile(&samples, 50.0),
        percentile(&samples, 95.0),
        last.expect("at least one run"),
    )
}

fn percentile(sorted: &[Duration], percent: f64) -> Duration {
    let rank = ((percent / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

#[test]
#[ignore = "benchmark: run with --release"]
fn quick_switch_and_search_stay_under_fifty_milliseconds() {
    let start = Instant::now();
    let mut index = Index::new();
    let mut bytes = 0;
    for number in 0..NOTES {
        let path = VaultPath::new(&format!("Notes/{number:05}.md")).expect("generated path");
        let source = note_source(number);
        bytes += source.len();
        index.upsert(path, &source);
    }
    let indexing = start.elapsed();
    assert_eq!(index.len(), NOTES);
    assert!(
        index.unresolved_links().is_empty(),
        "the generated links have to resolve"
    );
    assert!(
        (45..=60).contains(&(bytes / (1024 * 1024))),
        "the corpus is {} MB, not about 50 MB",
        bytes / (1024 * 1024)
    );

    let (quick_median, quick_p95, quick) = measure(|| index.quick_switch("llm priv", 20));
    let (words_median, words_p95, words) =
        measure(|| index.search("privacy latency", 50).expect("valid query"));
    let (phrase_median, phrase_p95, phrase) = measure(|| {
        index
            .search("\"quick brown fox\"", 50)
            .expect("valid query")
    });
    let (tag_median, tag_p95, tag) =
        measure(|| index.search("tag:generated", 50).expect("valid query"));

    assert!(!quick.is_empty(), "the quick-switch query has to match");
    for (name, hits) in [("words", &words), ("phrase", &phrase), ("tag", &tag)] {
        assert!(!hits.is_empty(), "the {name} query has to match");
    }
    assert_eq!(quick.len(), 20);

    eprintln!(
        "indexed {NOTES} notes in {indexing:?} ({} MB source)",
        bytes / (1024 * 1024)
    );
    eprintln!("quick_switch(\"llm priv\", 20): median {quick_median:?}, p95 {quick_p95:?}");
    eprintln!("plain words: median {words_median:?}, p95 {words_p95:?}");
    eprintln!("exact phrase: median {phrase_median:?}, p95 {phrase_p95:?}");
    eprintln!("tag filter: median {tag_median:?}, p95 {tag_p95:?}");

    // Typing one word in a search box: the first query scans the vault, the next ones only the
    // notes it accepted. Each step still has to answer inside the same budget.
    let mut session = SearchSession::default();
    let mut typing = Vec::new();
    for query in ["p", "pr", "pri", "priv", "priva", "privac", "privacy"] {
        let start = Instant::now();
        let hits = session.search(&index, query, 50).expect("valid query");
        typing.push((query, start.elapsed(), hits.len()));
    }
    assert!(typing.iter().all(|(_, elapsed, _)| *elapsed < TARGET));
    eprintln!(
        "session typing: {}",
        typing
            .iter()
            .map(|(query, elapsed, hits)| format!("{query} {elapsed:?} ({hits})"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    eprintln!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );

    for (name, p95) in [
        ("quick_switch", quick_p95),
        ("plain words", words_p95),
        ("exact phrase", phrase_p95),
        ("tag filter", tag_p95),
    ] {
        assert!(
            p95 < TARGET,
            "{name} p95 was {p95:?}, over the {TARGET:?} budget"
        );
    }
}
