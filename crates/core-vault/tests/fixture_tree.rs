#![cfg(not(target_arch = "wasm32"))]

use std::future::Future;
use std::path::Path;
use std::task::{Context, Poll, Waker};

use core_vault::{LocalFs, Node, Storage, VaultTree};

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

fn names(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(|node| node.path.file_name()).collect()
}

fn collect_files<'a>(nodes: &'a [Node], files: &mut Vec<&'a str>) {
    for node in nodes {
        if node.is_dir {
            collect_files(&node.children, files);
        } else {
            assert!(node.path.is_markdown(), "{} is not a note", node.path);
            files.push(node.path.as_str());
        }
    }
}

#[test]
fn sample_vault_top_level_matches_the_reference_tree() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault");
    let storage = LocalFs::open(&root).expect("the sample vault exists");
    let entries = block_on(storage.list()).unwrap();
    let tree = VaultTree::build(&entries);

    assert_eq!(
        names(tree.children()),
        [
            "Assets",
            "Daily",
            "index",
            "Journal",
            "Notes",
            "Personal & Identity",
            "Pitches",
            "References",
            "System & Maintenance",
            "Welcome.md",
        ]
    );

    let assets = &tree.children()[0];
    assert!(assets.is_dir);
    assert!(assets.children.is_empty());

    let index = &tree.children()[2];
    assert_eq!(
        names(&index.children),
        [
            "active-projects.md",
            "by-area.md",
            "config.md",
            "orphans.md",
            "SKILL.md",
            "stalled.md",
            "this-week.md",
        ]
    );

    let mut files = Vec::new();
    collect_files(tree.children(), &mut files);
    assert_eq!(files.len(), 32);
}
