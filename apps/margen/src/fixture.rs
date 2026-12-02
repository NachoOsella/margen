//! Test access to the sample vault. The editor autosaves and sync writes, so tests never open
//! `fixtures/sample-vault` directly: each test thread gets a private copy that is deleted when
//! the thread ends. Dropping the copy also checks that the tracked tree was left untouched.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault")
}

const BASELINE_SETTINGS: &str = "\
[appearance]
theme = \"gruvbox-material-dark-hard\"
ui_font = \"JetBrains Mono Nerd Font\"
code_font = \"\"
";

fn copy_tracked(from: &Path, to: &Path) -> bool {
    let Ok(output) = std::process::Command::new("git")
        .arg("-C")
        .arg(from)
        .args(["ls-files", "-z"])
        .output()
    else {
        return false;
    };
    if !output.status.success() || output.stdout.is_empty() {
        return false;
    }
    if fs::create_dir_all(to).is_err() {
        return false;
    }
    let mut copied = false;
    for entry in output.stdout.split(|&byte| byte == 0) {
        if entry.is_empty() {
            continue;
        }
        let Ok(rel) = std::str::from_utf8(entry) else {
            continue;
        };
        let rel_path = Path::new(rel);
        if rel_path.starts_with(".trash")
            || rel_path.starts_with(".app/local")
            || rel_path.starts_with(".app/cache")
        {
            continue;
        }
        let src = from.join(rel_path);
        if !src.is_file() {
            continue;
        }
        let dst = to.join(rel_path);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).expect("the fixture copy folder");
        }
        fs::copy(&src, &dst).expect("a fixture file");
        copied = true;
    }
    copied
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("the fixture copy folder");
    for entry in fs::read_dir(from).expect("the fixture folder") {
        let entry = entry.expect("a fixture entry");
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".trash"
            || (from.file_name().is_some_and(|parent| parent == ".app")
                && (name == "local" || name == "cache"))
        {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a fixture entry type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("a fixture file");
        }
    }
}

/// Every file path and its bytes, in a stable order.
fn snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).expect("the fixture folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.push((path.clone(), Vec::new()));
                walk(&path, out);
            } else {
                out.push((path.clone(), fs::read(&path).unwrap_or_default()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out.sort();
    out
}

struct Copy {
    path: PathBuf,
    before: Vec<(PathBuf, Vec<u8>)>,
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
        if !std::thread::panicking() && snapshot(&source()) != self.before {
            panic!("a test wrote into the tracked fixtures/sample-vault; use fixture::root()");
        }
    }
}

thread_local! {
    static COPY: RefCell<Option<Copy>> = const { RefCell::new(None) };
}

/// The calling test's private copy of the sample vault, created on first use.
pub fn root() -> PathBuf {
    COPY.with(|cell| {
        cell.borrow_mut()
            .get_or_insert_with(|| {
                static NEXT: AtomicU64 = AtomicU64::new(0);
                let path = std::env::temp_dir().join(format!(
                    "margen-fixture-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                let _ = fs::remove_dir_all(&path);
                if !copy_tracked(&source(), &path) {
                    copy_tree(&source(), &path);
                }
                let app_dir = path.join(".app");
                fs::create_dir_all(&app_dir).expect("the fixture .app folder");
                fs::write(app_dir.join("settings.toml"), BASELINE_SETTINGS)
                    .expect("baseline fixture settings");
                Copy {
                    path,
                    before: snapshot(&source()),
                }
            })
            .path
            .clone()
    })
}
