//! Heap accounting for the note index.
//!
//! Run it in release mode; debug builds and the test harness add noise to the numbers:
//!
//! ```sh
//! CORE_INDEX_VAULT=/path/to/vault cargo test -p core-index --release --test memory -- --ignored --nocapture
//! ```
//!
//! The test reads a Markdown folder and prints the live and peak heap around loading the sources,
//! building the index two ways, cloning a snapshot and replacing one note while a snapshot is
//! alive. Allocations are counted across the whole process by the allocator below.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use core_index::Index;
use core_vault::VaultPath;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let moved = unsafe { System.realloc(pointer, layout, new_size) };
        if !moved.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            let live = LIVE.fetch_add(new_size, Ordering::Relaxed) + new_size;
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

fn peak() -> usize {
    PEAK.load(Ordering::Relaxed)
}

fn mark() -> (usize, usize) {
    (live(), peak())
}

fn mb(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn report(label: &str, before: (usize, usize), source: usize) {
    let after = mark();
    eprintln!(
        "{label}: live {:+.1} MiB, peak {:+.1} MiB, total live {:.1} MiB ({:.2}x {:.1} MiB of source)",
        (after.0 as isize - before.0 as isize) as f64 / (1024.0 * 1024.0),
        (after.1 as isize - before.1 as isize) as f64 / (1024.0 * 1024.0),
        mb(after.0),
        after.0 as f64 / source as f64,
        mb(source)
    );
}

fn read_vault(root: &str) -> Vec<(VaultPath, String)> {
    let mut sources = Vec::new();
    let mut folders = vec![std::path::PathBuf::from(root)];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("readable vault folder") {
            let path = entry.expect("readable entry").path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .expect("inside the vault")
                .to_string_lossy()
                .replace('\\', "/");
            let source = std::fs::read_to_string(&path).expect("UTF-8 note");
            sources.push((VaultPath::new(&relative).expect("valid path"), source));
        }
    }
    sources
}

#[test]
#[ignore = "memory benchmark: run with --release and CORE_INDEX_VAULT"]
fn index_memory_against_a_synthetic_vault() {
    let root = std::env::var("CORE_INDEX_VAULT").expect("CORE_INDEX_VAULT names a Markdown folder");
    let sources = read_vault(&root);
    let total: usize = sources.iter().map(|(_, source)| source.len()).sum();
    eprintln!(
        "loaded {} notes, {:.1} MiB of source, live {:.1} MiB",
        sources.len(),
        mb(total),
        mb(live())
    );

    // The owned-string entry point copies each source into the record; the shared entry point
    // keeps the caller's allocation, which is what a web vault can hand over.
    let shared: Vec<(VaultPath, Arc<str>)> = sources
        .iter()
        .map(|(path, source)| (path.clone(), Arc::from(source.as_str())))
        .collect();
    drop(sources);
    let before = mark();
    let started = Instant::now();
    let index = Index::from_shared_sources(shared);
    report("build from shared strings", before, total);
    eprintln!("shared build took {:?}", started.elapsed());

    let before = mark();
    let snapshot = index.clone();
    report("clone", before, total);

    // The snapshot and the index share every record, so this edit is the cost of one note plus
    // the copy-on-write maps, not a second vault.
    let any = index.paths().next().expect("at least one note").clone();
    let original = index
        .note(&any)
        .expect("the first note")
        .source()
        .to_owned();
    let mut edited = snapshot;
    let before = mark();
    edited.upsert(any.clone(), &format!("{original}\nOne more prose line.\n"));
    report("upsert keeping links", before, total);

    let mut links_changed = edited;
    let before = mark();
    links_changed.upsert(any, "# Edited\n\nNo links remain.\n");
    report("upsert changing links", before, total);

    drop(index);
    drop(links_changed);
    eprintln!("after dropping every index: {:.1} MiB live", mb(live()));
}
