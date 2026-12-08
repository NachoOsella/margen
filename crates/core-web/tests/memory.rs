//! Heap accounting for the web store against a synthetic vault.
//!
//! ```sh
//! CORE_WEB_VAULT=/path/to/vault cargo test -p core-web --release --test memory -- --ignored --nocapture
//! ```
//!
//! The allocator counts the whole process, including the in-memory cache (which the browser
//! keeps in IndexedDB instead). The report prints both the raw numbers and the cache-adjusted
//! live heap, so a change in the store's own ownership is still visible.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use core_sync::{SyncTarget, blob_sha};
use core_vault::VaultPath;
use core_web::{
    CacheBackend, MemoryCache, SESSION_META_KEY, SYNC_META_KEY, WebSession, WebSyncMeta,
    WebVaultStore, base_meta_key,
};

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

fn mb(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn mark() -> (usize, usize) {
    (live(), peak())
}

fn report(label: &str, before: (usize, usize), source: usize) {
    let after = mark();
    eprintln!(
        "{label}: live {:+.1} MiB, peak {:+.1} MiB, total live {:.1} MiB, peak {:.1} MiB ({:.2}x {:.1} MiB of source)",
        (after.0 as isize - before.0 as isize) as f64 / (1024.0 * 1024.0),
        (after.1 as isize - before.1 as isize) as f64 / (1024.0 * 1024.0),
        mb(after.0),
        mb(after.1),
        after.0 as f64 / source as f64,
        mb(source)
    );
}

fn read_vault(root: &str) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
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
            files.insert(relative, std::fs::read(&path).expect("readable note"));
        }
    }
    files
}

fn seed(cache: &MemoryCache, files: &BTreeMap<String, Vec<u8>>, bases: bool) {
    let mut meta = WebSyncMeta::default();
    meta.sync_state
        .set_target(SyncTarget::new("demo/vault", "main"));
    meta.last_commit = Some("c0ffee".to_owned());
    meta.last_tree = Some("7ree".to_owned());
    let session = WebSession::new(
        &core_github::Repo::parse("demo/vault").unwrap(),
        "main".to_owned(),
        &core_github::Token::new("synthetic-token"),
        Some("synthetic".to_owned()),
    );
    pollster::block_on(async {
        cache
            .put_meta(SESSION_META_KEY, &serde_json::to_vec(&session).unwrap())
            .await
            .unwrap();
        for (path, bytes) in files {
            let sha = blob_sha(bytes);
            cache.put_file(path, bytes).await.unwrap();
            meta.sync_state
                .set_blob(&VaultPath::new(path).unwrap(), sha.clone());
            if bases {
                meta.bases.insert(path.clone(), sha);
                cache.put_meta(&base_meta_key(path), bytes).await.unwrap();
            }
        }
        cache
            .put_meta(SYNC_META_KEY, &meta.to_json())
            .await
            .unwrap();
    });
}

#[test]
#[ignore = "memory benchmark: run with --release and CORE_WEB_VAULT"]
fn store_memory_against_a_synthetic_vault() {
    let root = std::env::var("CORE_WEB_VAULT").expect("CORE_WEB_VAULT names a Markdown folder");
    let files = read_vault(&root);
    let source: usize = files.values().map(Vec::len).sum();
    eprintln!(
        "read {} notes, {:.1} MiB of source, live {:.1} MiB",
        files.len(),
        mb(source),
        mb(live())
    );

    for bases in [false, true] {
        let cache = MemoryCache::new();
        seed(&cache, &files, bases);
        let started = Instant::now();
        let mut store = WebVaultStore::new(cache);
        let before = mark();
        pollster::block_on(store.load_from_cache()).expect("the seeded cache loads");
        report(
            if bases {
                "cold start with merge bases"
            } else {
                "cold start"
            },
            before,
            source,
        );
        eprintln!(
            "  {} notes indexed, {} bases, {} cached files, load took {:?}",
            store.index.len(),
            store.bases.len(),
            store.files.len(),
            started.elapsed()
        );

        let path = files
            .keys()
            .find(|path| path.ends_with(".md"))
            .expect("a note")
            .clone();
        let original = String::from_utf8(files[&path].clone()).expect("UTF-8");
        // The UI keeps the published snapshot alive between commands, so a store write has to
        // copy the map it shares. Without this holder the copy-on-write path is never taken.
        let published = std::sync::Arc::clone(&store.files);
        let edited = format!("{original}\nA new line from the memory probe.\n");
        let before = mark();
        pollster::block_on(store.save_note(&VaultPath::new(&path).unwrap(), &edited))
            .expect("the save succeeds");
        report("first save with a published snapshot", before, source);
        drop(published);

        for cycle in 1..=6 {
            let published = std::sync::Arc::clone(&store.files);
            let before = mark();
            let edited = format!("{original}\nCycle {cycle}.\n");
            pollster::block_on(store.save_note(&VaultPath::new(&path).unwrap(), &edited))
                .expect("the save succeeds");
            report(&format!("cycle {cycle} with a snapshot"), before, source);
            drop(published);
        }
        eprintln!(
            "  {} dirty, {} cached files after the cycles",
            store.dirty_paths().len(),
            store.files.len()
        );
    }
}
