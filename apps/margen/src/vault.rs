//! Vault loading and indexing for the shell.
//!
//! Disk access happens on a task thread. The headless tooling and tests load synchronously so a
//! snapshot always contains the same note; the native window starts empty and fills in when the
//! loader waker fires.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use core_markdown::{Document, parse};
use core_vault::{LocalFs, Node, Storage, TreeOptions, VaultPath, VaultTree};
use rune::Waker;
use rune::task;

pub struct LoadedNote {
    pub path: String,
    pub source: String,
    pub document: Document,
}

pub struct LoadedVault {
    pub tree: VaultTree,
    pub note: Option<LoadedNote>,
    pub note_error: Option<String>,
}

pub struct NodeMeta {
    pub is_dir: bool,
    pub parent: Option<String>,
    pub first_child: Option<String>,
}

/// Lookups built once per load: the tree shape for keyboard movement and the note paths for
/// wikilink resolution.
#[derive(Default)]
pub struct TreeIndex {
    pub nodes: HashMap<String, NodeMeta>,
    path_by_note: HashMap<String, String>,
    path_by_stem: HashMap<String, String>,
}

impl TreeIndex {
    pub fn resolve(&self, target: &str) -> Option<String> {
        let target = target.trim().trim_start_matches("./");
        let target = target.split('#').next().unwrap_or(target).trim();
        if target.is_empty() {
            return None;
        }
        let target = target.strip_suffix(".md").unwrap_or(target).to_lowercase();
        self.path_by_note
            .get(&target)
            .or_else(|| self.path_by_stem.get(&target))
            .cloned()
    }

    pub fn node(&self, path: &str) -> Option<&NodeMeta> {
        self.nodes.get(path)
    }
}

pub fn build_index(tree: &VaultTree) -> TreeIndex {
    let mut index = TreeIndex::default();
    visit_nodes(tree.children(), &mut index);
    index
}

fn visit_nodes(nodes: &[Node], index: &mut TreeIndex) {
    for node in nodes {
        let key = node.path.as_str().to_owned();
        index.nodes.insert(
            key.clone(),
            NodeMeta {
                is_dir: node.is_dir,
                parent: node.path.parent().map(str::to_owned),
                first_child: node
                    .children
                    .first()
                    .map(|child| child.path.as_str().to_owned()),
            },
        );
        if !node.is_dir && node.path.is_markdown() {
            let path = key.clone();
            let full = key[..key.len() - 3].to_lowercase();
            let stem = note_title(&key).to_lowercase();
            index.path_by_note.entry(full).or_insert(path.clone());
            index.path_by_stem.entry(stem).or_insert(path);
        }
        visit_nodes(&node.children, index);
    }
}

pub fn note_title(path: &str) -> String {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_owned()
}

pub fn display_name(path: &str, is_dir: bool) -> String {
    if is_dir {
        path.rsplit_once('/')
            .map_or(path, |(_, name)| name)
            .to_owned()
    } else {
        note_title(path)
    }
}

pub fn attachment_badge(path: &str) -> Option<String> {
    let extension = path.rsplit_once('.')?.1;
    if extension.eq_ignore_ascii_case("md") || extension.is_empty() {
        return None;
    }
    Some(extension.to_uppercase())
}

pub fn ancestors(path: &str) -> Vec<String> {
    let mut folders = Vec::new();
    let Some((parent, _)) = path.rsplit_once('/') else {
        return folders;
    };
    let mut current = String::new();
    for segment in parent.split('/') {
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(segment);
        folders.push(current.clone());
    }
    folders
}

fn read_note(fs: &LocalFs, path: &str) -> Result<LoadedNote, String> {
    let vault_path = VaultPath::new(path).map_err(|error| error.to_string())?;
    let source = block_on(fs.read_to_string(&vault_path)).map_err(|error| error.to_string())?;
    let document = parse(&source);
    Ok(LoadedNote {
        path: path.to_owned(),
        source,
        document,
    })
}

pub fn load_vault(root: &Path) -> Result<LoadedVault, String> {
    let fs = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    let entries = block_on(fs.list()).map_err(|error| error.to_string())?;
    let tree = VaultTree::build_with(
        &entries,
        TreeOptions {
            include_attachments: true,
        },
    );
    let chosen = default_note(&tree);
    let (note, note_error) = match chosen {
        Some(path) => match read_note(&fs, &path) {
            Ok(note) => (Some(note), None),
            Err(error) => (None, Some(error)),
        },
        None => (None, None),
    };
    Ok(LoadedVault {
        tree,
        note,
        note_error,
    })
}

pub fn load_note(root: &Path, path: &str) -> Result<LoadedNote, String> {
    let fs = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    read_note(&fs, path)
}

fn default_note(tree: &VaultTree) -> Option<String> {
    let mut notes = Vec::new();
    collect_notes(tree.children(), &mut notes);
    if notes.iter().any(|path| path == "index/active-projects.md") {
        return Some("index/active-projects.md".to_owned());
    }
    if notes.iter().any(|path| path == "Welcome.md") {
        return Some("Welcome.md".to_owned());
    }
    notes.into_iter().next()
}

fn collect_notes(nodes: &[Node], notes: &mut Vec<String>) {
    for node in nodes {
        if node.is_dir {
            collect_notes(&node.children, notes);
        } else if node.path.is_markdown() {
            notes.push(node.path.as_str().to_owned());
        }
    }
}

/// The storage futures never suspend, so one poll is enough. A no-op waker keeps this usable
/// without a runtime dependency.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(std::task::Waker::noop());
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

pub enum LoadMessage {
    Vault(Result<LoadedVault, String>),
    Note {
        request: u64,
        result: Result<LoadedNote, String>,
    },
}

#[derive(Clone, Default)]
pub struct Loader {
    inner: Arc<Mutex<LoaderInner>>,
}

#[derive(Default)]
struct LoaderInner {
    waker: Option<Waker>,
    messages: Vec<LoadMessage>,
}

impl Loader {
    pub fn set_waker(&self, waker: Waker) {
        let pending = {
            let mut inner = self.inner.lock().unwrap();
            inner.waker = Some(waker);
            !inner.messages.is_empty()
        };
        if pending {
            self.wake();
        }
    }

    pub fn start_vault(&self, root: PathBuf) {
        let loader = self.clone();
        let result = task::spawn("margen-vault", move || {
            loader.deliver(LoadMessage::Vault(load_vault(&root)));
        });
        if let Err(error) = result {
            self.deliver(LoadMessage::Vault(Err(error.to_string())));
        }
    }

    pub fn start_note(&self, root: PathBuf, request: u64, path: String) {
        let loader = self.clone();
        let task_path = path.clone();
        let result = task::spawn("margen-note", move || {
            loader.deliver(LoadMessage::Note {
                request,
                result: load_note(&root, &task_path),
            });
        });
        if let Err(error) = result {
            self.deliver(LoadMessage::Note {
                request,
                result: Err(error.to_string()),
            });
        }
    }

    pub fn take(&self) -> Vec<LoadMessage> {
        std::mem::take(&mut self.inner.lock().unwrap().messages)
    }

    fn deliver(&self, message: LoadMessage) {
        let waker = {
            let mut inner = self.inner.lock().unwrap();
            inner.messages.push(message);
            inner.waker.clone()
        };
        if let Some(waker) = waker {
            waker();
        }
    }

    fn wake(&self) {
        let waker = self.inner.lock().unwrap().waker.clone();
        if let Some(waker) = waker {
            waker();
        }
    }
}
