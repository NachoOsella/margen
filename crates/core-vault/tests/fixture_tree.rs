#![cfg(not(target_arch = "wasm32"))]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll, Waker};

use core_vault::{LocalFs, Node, Storage, VaultTree};

struct TempFixture {
    path: PathBuf,
}

impl Drop for TempFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn isolated_fixture(root: &Path) -> Option<TempFixture> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z"])
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    let counter = NEXT.fetch_add(1, Ordering::Relaxed);
    let temp = std::env::temp_dir().join(format!(
        "margen-core-vault-fixture-{}-{counter}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).ok()?;
    let fixture = TempFixture { path: temp };
    let mut copied = 0usize;
    for entry in output.stdout.split(|&byte| byte == 0) {
        if entry.is_empty() {
            continue;
        }
        let rel = std::str::from_utf8(entry).ok()?;
        let src = root.join(rel);
        if !src.is_file() {
            continue;
        }
        let dst = fixture.path.join(rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).ok()?;
        }
        std::fs::copy(&src, &dst).ok()?;
        copied += 1;
    }
    (copied > 0).then_some(fixture)
}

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
    let isolated = isolated_fixture(&root);
    let storage = LocalFs::open(
        isolated
            .as_ref()
            .map_or(root.as_path(), |fixture| fixture.path.as_path()),
    )
    .expect("the sample vault exists");
    let entries = block_on(storage.list()).unwrap();
    let tree = VaultTree::build(&entries);

    let folders: Vec<_> = tree
        .children()
        .iter()
        .take_while(|node| node.is_dir)
        .map(|node| node.path.file_name())
        .collect();
    assert_eq!(
        folders,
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
    let mut expected: Vec<_> = entries
        .iter()
        .filter(|entry| !entry.is_dir && entry.path.is_markdown())
        .map(|entry| entry.path.as_str())
        .collect();
    assert!(expected.contains(&"Welcome.md"));
    expected.sort_unstable();
    files.sort_unstable();
    assert_eq!(files, expected);
}
