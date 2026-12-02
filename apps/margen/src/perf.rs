//! Startup cost measurements. Ignored by default: run with
//! `MARGEN_PERF_VAULT=<dir> margen-cargo test --release -p margen perf -- --ignored --nocapture`.
//! Without the variable the sample vault is measured.

use std::path::PathBuf;
use std::time::Instant;

use core_index::Index;
use core_vault::{LocalFs, Storage, TreeOptions, VaultPath, VaultTree};

use crate::vault::{self, block_on};

fn vault_dir() -> PathBuf {
    std::env::var_os("MARGEN_PERF_VAULT").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault"),
        PathBuf::from,
    )
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore = "measurement, run explicitly"]
fn perf_startup_phases() {
    let root = vault_dir();
    let fs = LocalFs::open(&root).expect("the vault opens");

    let start = Instant::now();
    let entries = block_on(fs.list()).expect("the vault lists");
    let list = ms(start);

    let start = Instant::now();
    let tree = VaultTree::build_with(
        &entries,
        TreeOptions {
            include_attachments: true,
            ..TreeOptions::default()
        },
    );
    let tree_build = ms(start);

    let start = Instant::now();
    let tree_index = vault::build_tree_index(&tree);
    let tree_meta = ms(start);
    drop(tree_index);

    let paths: Vec<VaultPath> = entries
        .iter()
        .filter_map(|entry| VaultPath::new(entry.path.as_str()).ok())
        .filter(VaultPath::is_markdown)
        .collect();
    let start = Instant::now();
    let sources: Vec<(VaultPath, String)> = paths
        .iter()
        .filter_map(|path| Some((path.clone(), block_on(fs.read_to_string(path)).ok()?)))
        .collect();
    let read = ms(start);

    let start = Instant::now();
    let mut index = Index::new();
    for (path, source) in &sources {
        index.upsert(path.clone(), source);
    }
    let build_seq = ms(start);
    drop(index);
    let start = Instant::now();
    let index = Index::from_sources(sources);
    drop(index);
    let build = ms(start);

    let start = Instant::now();
    let loaded = vault::load_vault(std::slice::from_ref(&root)).expect("the vault loads");
    let total = ms(start);

    let note = paths
        .first()
        .expect("the vault has notes")
        .as_str()
        .to_owned();
    let start = Instant::now();
    vault::load_note(&root, &note).expect("a note opens");
    let open = ms(start);

    println!(
        "notes={} list={list:.1}ms tree={tree_build:.1}ms tree_meta={tree_meta:.1}ms read={read:.1}ms \
         index_seq={build_seq:.1}ms index_par={build:.1}ms load_vault_total={total:.1}ms open_note={open:.2}ms (indexed {})",
        paths.len(),
        loaded.index.len()
    );

    // Guard independent of disk speed: the batched build must not cost more than twice the
    // sequential parse measured in the same run, even on a single-core host.
    assert!(
        build <= build_seq * 2.0 + 5.0,
        "from_sources took {build:.0} ms against {build_seq:.0} ms sequential"
    );
}
