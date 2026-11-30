//! Synthetic benchmark for the two interactions the PRD budgets at 50 ms.
//!
//! Run it in release mode; the debug profile says nothing about the target:
//!
//! ```sh
//! cargo test -p core-index --release --test benchmark -- --ignored --nocapture
//! ```
//!
//! The vault is generated in memory: 10,000 notes, a few KB each, with frontmatter aliases,
//! nested tags and resolved links. Every note matches the queries, so both measurements include
//! scoring and sorting the whole vault.

use std::time::{Duration, Instant};

use core_index::Index;
use core_vault::VaultPath;

const NOTES: usize = 10_000;
const RUNS: usize = 5;
const TARGET: Duration = Duration::from_millis(50);

fn note_source(number: usize) -> String {
    let mut source = String::with_capacity(3_200);
    source.push_str("---\n");
    source.push_str(&format!(
        "aliases: [\"local models {number}\", \"privacy note {number}\"]\n"
    ));
    source.push_str(&format!("tags: [generated, area/block-{}]\n", number % 10));
    source.push_str("---\n\n");
    source.push_str(&format!("# Synthetic note {number}\n\n"));
    for paragraph in 0..12 {
        source.push_str(&format!(
            "Paragraph {paragraph} of note {number} discusses local models, privacy and latency for \
             note-taking. The quick brown fox jumps over the lazy dog while the vault keeps \
             growing and the reading queue stays full. See [[Note {:05}]] for the next entry.\n\n",
            (number + paragraph + 1) % NOTES
        ));
    }
    source
}

fn measure<T>(mut run: impl FnMut() -> T) -> (Duration, Duration, T) {
    let mut best = Duration::MAX;
    let mut total = Duration::ZERO;
    let mut last = None;
    for _ in 0..RUNS {
        let start = Instant::now();
        let value = run();
        let elapsed = start.elapsed();
        best = best.min(elapsed);
        total += elapsed;
        last = Some(value);
    }
    (best, total / RUNS as u32, last.expect("at least one run"))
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

    let (quick_best, quick_average, quick) = measure(|| index.quick_switch("llm priv", 20));
    let (search_best, search_average, hits) =
        measure(|| index.search("privacy latency", 50).expect("valid query"));

    assert!(!quick.is_empty(), "the benchmark query has to match");
    assert!(!hits.is_empty(), "the benchmark query has to match");
    assert_eq!(quick.len(), 20);

    eprintln!(
        "indexed {NOTES} notes in {indexing:?} ({} MB source, {} notes)",
        bytes / (1024 * 1024),
        index.len()
    );
    eprintln!("quick_switch(\"llm priv\", 20): best {quick_best:?}, average {quick_average:?}");
    eprintln!("search(\"privacy latency\", 50): best {search_best:?}, average {search_average:?}");
    eprintln!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );

    assert!(
        quick_best < TARGET,
        "quick_switch took {quick_best:?}, over the {TARGET:?} budget"
    );
    assert!(
        search_best < TARGET,
        "search took {search_best:?}, over the {TARGET:?} budget"
    );
}
