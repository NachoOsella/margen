//! Vault loading and indexing for the shell.
//!
//! Listing, reading, parsing, the tree and the link index all run on a task thread. The headless
//! tooling and tests load synchronously so a snapshot always contains the same note; the native
//! window starts empty and fills in when the loader waker fires.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use core_config::{Platform, Settings, WarningKind};
use core_index::{Index, SearchOptions};
use core_markdown::{Document, parse};
use core_vault::{Entry, LocalFs, Node, Storage, TreeOptions, VaultError, VaultPath, VaultTree};

use crate::graph::GraphData;
use rune::Waker;
use rune::task;

pub struct LoadedNote {
    pub path: String,
    pub source: String,
    pub document: Document,
}

pub struct LoadedVault {
    pub root: PathBuf,
    pub tree: VaultTree,
    pub tree_index: TreeIndex,
    /// Shared with the operations worker, so it never reads and parses the vault a second time.
    pub index: Arc<Index>,
    /// The listing `index` was read from, so the worker can tell which notes it may trust.
    pub listed: Vec<Entry>,
    /// Notes and resolved wiki links, built here so opening the graph never touches the index
    /// on the UI thread.
    pub graph: GraphData,
    pub note: Option<LoadedNote>,
    pub note_error: Option<String>,
    pub settings: LoadedSettings,
    /// Trash entries from an older build were left in place; true only the first time.
    pub legacy_trash: bool,
}

/// The vault as it is on disk after a sync: a fresh tree and index, and the open notes' text.
pub struct LoadedRefresh {
    pub tree: VaultTree,
    pub tree_index: TreeIndex,
    pub index: Arc<Index>,
    /// The listing `index` was read from, so the worker can tell which notes it may trust.
    pub listed: Vec<Entry>,
    pub graph: GraphData,
    /// The open notes that could still be read, as they are on disk now.
    pub notes: Vec<LoadedNote>,
}

/// Rebuilds the tree and index, and rereads the notes open in tabs. Runs off the UI thread.
pub fn refresh_vault(root: &Path, open: &[String]) -> Result<LoadedRefresh, String> {
    let fs = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    let entries = block_on(fs.list()).map_err(|error| error.to_string())?;
    let tree = VaultTree::build_with(
        &entries,
        TreeOptions {
            include_attachments: true,
            ..TreeOptions::default()
        },
    );
    let tree_index = build_tree_index(&tree);
    let mut paths = Vec::new();
    collect_notes(tree.children(), &mut paths);
    let mut sources = Vec::with_capacity(paths.len());
    for path in &paths {
        let Ok(vault_path) = VaultPath::new(path) else {
            continue;
        };
        if let Ok(source) = read_source(&fs, &vault_path) {
            sources.push((vault_path, source));
        }
    }
    let index = Arc::new(Index::from_sources(sources));
    let graph = GraphData::from_index(&index);
    let notes = open
        .iter()
        .filter_map(|path| read_note(&fs, path).ok())
        .collect();
    Ok(LoadedRefresh {
        tree,
        tree_index,
        index,
        listed: entries,
        graph,
        notes,
    })
}

/// The vault's `[settings]` file, read on the loader thread.
///
/// `config` is always usable: a missing file means the defaults. `writable` is false when the
/// file exists but could not be read or parsed, so the settings screen never replaces content it
/// could not parse.
pub struct LoadedSettings {
    pub config: Settings,
    pub writable: bool,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    pub(crate) themes: crate::settings::themes::Themes,
}

pub struct NodeMeta {
    pub is_dir: bool,
    pub parent: Option<String>,
    pub first_child: Option<String>,
}

/// The tree shape used by keyboard movement. The link index lives in `core_index`.
#[derive(Default)]
pub struct TreeIndex {
    nodes: HashMap<String, NodeMeta>,
}

impl TreeIndex {
    pub fn node(&self, path: &str) -> Option<&NodeMeta> {
        self.nodes.get(path)
    }
}

pub fn build_tree_index(tree: &VaultTree) -> TreeIndex {
    let mut index = TreeIndex::default();
    visit_nodes(tree.children(), &mut index);
    index
}

fn visit_nodes(nodes: &[Node], index: &mut TreeIndex) {
    for node in nodes {
        let key = node.path.as_str().to_owned();
        index.nodes.insert(
            key,
            NodeMeta {
                is_dir: node.is_dir,
                parent: node.path.parent().map(str::to_owned),
                first_child: node
                    .children
                    .first()
                    .map(|child| child.path.as_str().to_owned()),
            },
        );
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

fn read_source(fs: &LocalFs, path: &VaultPath) -> Result<String, String> {
    block_on(fs.read_to_string(path)).map_err(|error| error.to_string())
}

fn read_note(fs: &LocalFs, path: &str) -> Result<LoadedNote, String> {
    let vault_path = VaultPath::new(path).map_err(|error| error.to_string())?;
    let source = read_source(fs, &vault_path)?;
    let document = parse(&source);
    Ok(LoadedNote {
        path: path.to_owned(),
        source,
        document,
    })
}

/// Opens the first readable candidate folder, lists it, builds the explorer tree and the link
/// index, and reads the startup note. Everything here runs off the UI thread except a synchronous
/// headless or test load.
pub fn load_vault(candidates: &[PathBuf]) -> Result<LoadedVault, String> {
    let mut first_error = None;
    let mut opened = None;
    for candidate in candidates {
        match LocalFs::open(candidate) {
            Ok(fs) => {
                opened = Some(fs);
                break;
            }
            Err(error) => {
                first_error.get_or_insert_with(|| format!("{}: {error}", candidate.display()));
            }
        }
    }
    let fs =
        opened.ok_or_else(|| first_error.unwrap_or_else(|| "no vault folder given".to_owned()))?;
    let root = fs.root().to_path_buf();
    // Best effort: a failed prune only leaves the trash larger and never touches notes.
    let legacy_trash = fs
        .prune_trash(
            &core_vault::TrashPolicy::default(),
            std::time::SystemTime::now(),
        )
        .is_ok_and(|report| report.legacy_unreported);
    let settings = read_settings(&fs);
    let entries = block_on(fs.list()).map_err(|error| error.to_string())?;
    let tree = VaultTree::build_with(
        &entries,
        TreeOptions {
            include_attachments: true,
            ..TreeOptions::default()
        },
    );
    let tree_index = build_tree_index(&tree);

    let mut notes = Vec::new();
    collect_notes(tree.children(), &mut notes);
    let chosen = default_note(&notes);
    let mut note = None;
    let mut note_error = None;
    let mut sources = Vec::with_capacity(notes.len());
    for path in &notes {
        let Ok(vault_path) = VaultPath::new(path) else {
            continue;
        };
        match read_source(&fs, &vault_path) {
            Ok(source) => {
                if chosen.as_deref() == Some(path.as_str()) {
                    note = Some(LoadedNote {
                        path: path.clone(),
                        document: parse(&source),
                        source: source.clone(),
                    });
                }
                sources.push((vault_path, source));
            }
            Err(error) if chosen.as_deref() == Some(path.as_str()) => {
                note_error = Some(error);
            }
            Err(_) => {}
        }
    }
    let index = Arc::new(Index::from_sources(sources));

    let graph = GraphData::from_index(&index);
    Ok(LoadedVault {
        root,
        tree,
        tree_index,
        index,
        listed: entries,
        graph,
        note,
        note_error,
        settings,
        legacy_trash,
    })
}

/// Reads `.app/settings.toml`. A missing file is not an error: the defaults apply and the first
/// edit creates the file.
fn read_settings(fs: &LocalFs) -> LoadedSettings {
    let mut loaded = read_settings_file(fs);
    let (themes, warnings) = crate::settings::themes::discover(fs);
    loaded.themes = themes;
    loaded.warnings.extend(warnings);
    loaded
}

fn read_settings_file(fs: &LocalFs) -> LoadedSettings {
    let defaults = || LoadedSettings {
        config: Settings::default(),
        writable: true,
        error: None,
        warnings: Vec::new(),
        themes: Default::default(),
    };
    let path =
        VaultPath::new(core_config::VAULT_SETTINGS_PATH).expect("the settings path is valid");
    let source = match block_on(fs.read_to_string(&path)) {
        Ok(source) => source,
        Err(core_vault::VaultError::NotFound { .. }) => return defaults(),
        Err(error) => {
            return LoadedSettings {
                error: Some(format!("Could not read {}: {error}", path.as_str())),
                writable: false,
                ..defaults()
            };
        }
    };
    match Settings::parse(&source, Platform::current()) {
        Ok(loaded) => LoadedSettings {
            // Conflicts have their own section on the hotkeys page.
            warnings: loaded
                .warnings
                .into_iter()
                .filter(|warning| warning.kind != WarningKind::Conflict)
                .map(|warning| warning.to_string())
                .collect(),
            config: loaded.value,
            ..defaults()
        },
        Err(error) => LoadedSettings {
            error: Some(format!(
                "{} is not valid TOML, so its values are ignored: {error}",
                path.as_str()
            )),
            writable: false,
            ..defaults()
        },
    }
}

pub fn load_note(root: &Path, path: &str) -> Result<LoadedNote, String> {
    let fs = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    read_note(&fs, path)
}

fn default_note(notes: &[String]) -> Option<String> {
    if notes.iter().any(|path| path == "index/active-projects.md") {
        return Some("index/active-projects.md".to_owned());
    }
    if notes.iter().any(|path| path == "Welcome.md") {
        return Some("Welcome.md".to_owned());
    }
    notes.first().cloned()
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
    Vault(Box<Result<LoadedVault, String>>),
    Device(Box<core_config::DeviceSettings>),
    Refresh(Box<Result<LoadedRefresh, String>>),
    Note {
        request: u64,
        result: Result<LoadedNote, String>,
    },
    Search {
        generation: u64,
        revision: u64,
        result: Result<crate::search::Results, String>,
    },
    /// An index with queued edits applied on a worker. `epoch` names the index it started from.
    Index {
        epoch: u64,
        index: Box<Index>,
    },
    /// An unlinked-mention scan for request `generation`.
    Mentions {
        generation: u64,
        hits: Vec<core_index::Backlink>,
    },
}

/// A change to one note's index record, applied off the UI thread.
#[derive(Clone)]
pub enum IndexEdit {
    /// Parse `source` and replace the record of the path.
    Upsert(VaultPath, String),
    /// Install a record a worker already parsed.
    Insert(Box<core_index::Note>),
    /// Reconcile the path against disk: upsert current text if present, remove if missing.
    Refresh(VaultPath),
}

impl IndexEdit {
    pub fn path(&self) -> &VaultPath {
        match self {
            IndexEdit::Upsert(path, _) | IndexEdit::Refresh(path) => path,
            IndexEdit::Insert(note) => &note.path,
        }
    }

    pub fn into_path(self) -> VaultPath {
        match self {
            IndexEdit::Upsert(path, _) | IndexEdit::Refresh(path) => path,
            IndexEdit::Insert(note) => note.path.clone(),
        }
    }

    pub fn apply(self, root: &Path, index: &mut Index) {
        match self {
            IndexEdit::Upsert(path, source) => index.upsert(path, &source),
            IndexEdit::Insert(note) => index.insert(*note),
            IndexEdit::Refresh(path) => {
                if root.as_os_str().is_empty() {
                    return;
                }
                let Ok(fs) = LocalFs::open(root) else {
                    return;
                };
                match read_source_outcome(&fs, &path) {
                    Ok(source) => index.upsert(path, &source),
                    Err(VaultError::NotFound { .. }) => {
                        index.remove(&path);
                    }
                    Err(_) => {}
                }
            }
        }
    }
}

fn read_source_outcome(fs: &LocalFs, path: &VaultPath) -> Result<String, VaultError> {
    block_on(fs.read_to_string(path))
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

    pub fn start_vault(&self, candidates: Vec<PathBuf>) {
        let loader = self.clone();
        let result = task::spawn("margen-vault", move || {
            loader.deliver(LoadMessage::Vault(Box::new(load_vault(&candidates))));
        });
        if let Err(error) = result {
            self.deliver(LoadMessage::Vault(Box::new(Err(error.to_string()))));
        }
    }

    /// Rebuilds the tree and index after a sync, off the UI thread.
    pub fn start_refresh(&self, root: PathBuf, open: Vec<String>) {
        let loader = self.clone();
        let result = task::spawn("margen-refresh", move || {
            loader.deliver(LoadMessage::Refresh(Box::new(refresh_vault(&root, &open))));
        });
        if let Err(error) = result {
            self.deliver(LoadMessage::Refresh(Box::new(Err(error.to_string()))));
        }
    }

    /// Search the shared index off the UI thread and wake the window with the answer.
    pub fn start_search(
        &self,
        index: Arc<Index>,
        revision: u64,
        generation: u64,
        query: String,
        options: SearchOptions,
    ) {
        let loader = self.clone();
        let result = task::spawn("margen-search", move || {
            loader.deliver(LoadMessage::Search {
                generation,
                revision,
                result: crate::search::run(&index, &query, options)
                    .map_err(|error| error.to_string()),
            });
        });
        if let Err(error) = result {
            self.deliver(LoadMessage::Search {
                generation,
                revision,
                result: Err(error.to_string()),
            });
        }
    }

    /// Copy `base`, apply `edits` in order and hand the new index back. The copy and the parsing
    /// happen on the task thread, so the window never clones a large index, and the copy shares
    /// every note record with `base`: a save costs one pointer per note, not one copy of its text.
    pub fn start_index_update(
        &self,
        root: PathBuf,
        base: Arc<Index>,
        epoch: u64,
        edits: Vec<IndexEdit>,
    ) {
        let loader = self.clone();
        let job = move || {
            let mut index = (*base).clone();
            for edit in edits {
                edit.apply(&root, &mut index);
            }
            loader.deliver(LoadMessage::Index {
                epoch,
                index: Box::new(index),
            });
        };
        let job = Arc::new(Mutex::new(Some(job)));
        let spawned = {
            let job = Arc::clone(&job);
            task::spawn("margen-index", move || {
                if let Some(job) = job.lock().unwrap().take() {
                    job();
                }
            })
        };
        if spawned.is_err() {
            // Without a task thread the update still has to land.
            if let Some(job) = job.lock().unwrap().take() {
                job();
            }
        }
    }

    /// Scan `index` for unlinked mentions of `path`. The scan stops once `latest` names a newer
    /// request, and its answer is then dropped.
    pub fn start_mentions(
        &self,
        index: Arc<Index>,
        path: VaultPath,
        limit: usize,
        generation: u64,
        latest: Arc<AtomicU64>,
    ) {
        let loader = self.clone();
        let result = task::spawn("margen-mentions", move || {
            let stale = || latest.load(Ordering::Relaxed) != generation;
            let scan = index.unlinked_mentions(&path, limit, &stale);
            if scan.complete && !stale() {
                loader.deliver(LoadMessage::Mentions {
                    generation,
                    hits: scan.hits,
                });
            }
        });
        if let Err(error) = result {
            let _ = error;
        }
    }

    pub fn start_device(&self, path: PathBuf) {
        let loader = self.clone();
        let result = task::spawn("margen-device", move || {
            loader.deliver(LoadMessage::Device(Box::new(crate::device::read(&path))));
        });
        if let Err(error) = result {
            let _ = error;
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
