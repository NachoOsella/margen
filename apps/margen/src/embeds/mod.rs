//! Attachments in the reading view: images, PDFs, audio and note transclusions.
//!
//! Resolution works from the vault listing ([`resolve`]). Reads, hashing and decoding run on a
//! task thread, refuse symlinks and files that leave the vault, and stop at [`MAX_IMAGE_BYTES`]
//! however large the file has grown. Decoded images are kept under a total byte budget.

mod resolve;
mod view;

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use core_vault::{Node, VaultPath, VaultTree};
use rune::{Image, ImageCache, Waker, task};

pub use resolve::Kind;
pub use view::{ImageLightbox, Target, lightbox_overlay, view};

use resolve::Files;

/// Larger files are not read for the reading view.
const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
/// Decoded pictures kept at once; the least recently drawn are dropped above it.
const CACHE_BUDGET: usize = 256 * 1024 * 1024;

struct Entry {
    image: Image,
    /// Larger of the encoded and decoded sizes, counted against the budget.
    bytes: usize,
    used: u64,
    /// Flips once the app has been told the decode finished.
    announced: bool,
}

enum Slot {
    Loading,
    Image(Entry),
    Failed,
}

#[derive(Default)]
struct Store {
    slots: HashMap<String, Slot>,
    clock: u64,
    changed: bool,
}

impl Store {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn insert(&mut self, path: &str, image: Image, encoded: usize, budget: usize) {
        let used = self.tick();
        let entry = Entry {
            image,
            bytes: encoded,
            used,
            announced: false,
        };
        self.slots.insert(path.to_owned(), Slot::Image(entry));
        self.evict(path, budget);
    }

    /// Drops least recently used pictures until the total fits, never `keep`. A handle a view
    /// still holds stays valid: the drawn element owns its own reference to the pixels.
    fn evict(&mut self, keep: &str, budget: usize) {
        loop {
            let mut total = 0;
            let mut oldest: Option<(&String, u64)> = None;
            for (path, slot) in &mut self.slots {
                let Slot::Image(entry) = slot else { continue };
                entry.bytes = entry.bytes.max(entry.image.decoded_bytes());
                total += entry.bytes;
                if path != keep && oldest.is_none_or(|(_, used)| entry.used < used) {
                    oldest = Some((path, entry.used));
                }
            }
            let Some((victim, _)) = oldest else { return };
            if total <= budget {
                return;
            }
            let victim = victim.clone();
            self.slots.remove(&victim);
        }
    }
}

/// What the view sees of an image slot.
pub enum Picture {
    Pending,
    Ready(Image),
    Failed,
}

pub struct Embeds {
    files: Files,
    root: PathBuf,
    store: Arc<Mutex<Store>>,
    waker: Waker,
    cache: Arc<ImageCache>,
    budget: usize,
    /// Headless runs and tests load on the calling thread so a snapshot is deterministic.
    sync: bool,
}

impl Default for Embeds {
    fn default() -> Self {
        let waker: Waker = Arc::new(|| {});
        Self {
            files: Files::default(),
            root: PathBuf::new(),
            store: Arc::default(),
            cache: Arc::new(ImageCache::new(waker.clone())),
            waker,
            budget: CACHE_BUDGET,
            sync: false,
        }
    }
}

impl Embeds {
    pub fn with_sync(sync: bool) -> Self {
        Self {
            sync,
            ..Self::default()
        }
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.cache = Arc::new(ImageCache::new(waker.clone()));
        self.waker = waker;
        *self.store.lock().unwrap() = Store::default();
    }

    /// Replaces the file listing after the vault loads.
    pub fn adopt(&mut self, root: &Path, tree: &VaultTree) {
        let mut paths = Vec::new();
        collect(tree.children(), &mut paths);
        self.files = Files::new(paths);
        self.root = root.to_path_buf();
        *self.store.lock().unwrap() = Store::default();
    }

    pub fn resolve(
        &self,
        source: &str,
        target: &str,
        attachment_folder: &str,
        loose: bool,
    ) -> Option<String> {
        self.files.resolve(source, target, attachment_folder, loose)
    }

    /// The absolute path of a vault file, only when it is still a regular file inside the vault
    /// with no symlink on the way. Checked again at every call, so a file swapped for a link
    /// after the listing is refused.
    pub fn openable(&self, path: &str) -> Option<PathBuf> {
        safe_file(&self.root, path)
    }

    /// True when something finished loading or decoding since the last call, so the view reruns.
    pub fn take_dirty(&self) -> bool {
        let mut store = self.store.lock().unwrap();
        let mut changed = std::mem::take(&mut store.changed);
        for slot in store.slots.values_mut() {
            if let Slot::Image(entry) = slot
                && !entry.announced
                && entry.image.is_ready()
            {
                entry.announced = true;
                changed = true;
            }
        }
        changed
    }

    /// The picture for a vault file, starting the read and decode the first time it is asked for.
    pub fn picture(&self, path: &str) -> Picture {
        {
            let mut store = self.store.lock().unwrap();
            let used = store.tick();
            match store.slots.get_mut(path) {
                Some(Slot::Loading) => return Picture::Pending,
                Some(Slot::Failed) => return Picture::Failed,
                Some(Slot::Image(entry)) => {
                    entry.used = used;
                    return Picture::Ready(entry.image.clone());
                }
                None => {}
            }
            if !self.sync {
                store.slots.insert(path.to_owned(), Slot::Loading);
            }
        }
        let job = Job {
            root: self.root.clone(),
            path: path.to_owned(),
            store: self.store.clone(),
            cache: self.cache.clone(),
            waker: self.waker.clone(),
            budget: self.budget,
        };
        if self.sync {
            job.run(true);
            return self.picture(path);
        }
        let started = task::spawn("margen-embed", move || job.run(false));
        if started.is_err() {
            self.store
                .lock()
                .unwrap()
                .slots
                .insert(path.to_owned(), Slot::Failed);
            return Picture::Failed;
        }
        Picture::Pending
    }
}

struct Job {
    root: PathBuf,
    path: String,
    store: Arc<Mutex<Store>>,
    cache: Arc<ImageCache>,
    waker: Waker,
    budget: usize,
}

impl Job {
    /// Reads, hashes and starts the decode. The cache hashes the whole encoded file, so this must
    /// not run on the UI thread. `wait` blocks until the decode ends, for deterministic snapshots.
    fn run(self, wait: bool) {
        let loaded = read_bounded(&self.root, &self.path, MAX_IMAGE_BYTES);
        let slot = loaded.map(|bytes| {
            let encoded = bytes.len();
            let image = self.cache.load(bytes);
            if wait {
                let _ = image.wait();
            }
            (image, encoded)
        });
        let mut store = self.store.lock().unwrap();
        match slot {
            Some((image, encoded)) => store.insert(&self.path, image, encoded, self.budget),
            None => {
                store.slots.insert(self.path.clone(), Slot::Failed);
            }
        }
        store.changed = true;
        drop(store);
        (self.waker)();
    }
}

/// The file's path when every component below `root` is a real entry (no symlink) and the result
/// is a regular file whose canonical path is inside `root`.
///
/// `root` is the canonical path `LocalFs` stored when the vault opened and is never resolved
/// again: a root replaced by a link makes the canonical path of every file leave it, so reads
/// are refused. A swap between this check and the later open remains possible; the std library
/// has no portable `openat`, so that window is accepted, as in `LocalFs`. The PDF viewer checks
/// every path through this too, so both agree on what a vault file is.
pub(crate) fn safe_file(root: &Path, path: &str) -> Option<PathBuf> {
    VaultPath::new(path).ok()?;
    let mut current = root.to_path_buf();
    for segment in path.split('/') {
        current.push(segment);
        if fs::symlink_metadata(&current)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
    }
    if !fs::symlink_metadata(&current).ok()?.is_file() {
        return None;
    }
    let canonical = current.canonicalize().ok()?;
    canonical.starts_with(root).then_some(canonical)
}

/// Reads at most `limit` bytes of a vault file: one more byte is requested, so a file that grew
/// after it was listed is rejected without being read whole.
fn read_bounded(root: &Path, path: &str, limit: u64) -> Option<Vec<u8>> {
    let file = File::open(safe_file(root, path)?).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn collect(nodes: &[Node], paths: &mut Vec<String>) {
    for node in nodes {
        if node.is_dir {
            collect(&node.children, paths);
        } else {
            paths.push(node.path.as_str().to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rune::{Env, Runtime};

    use crate::{State, pane_key, view};

    use super::*;

    #[test]
    fn a_note_shows_images_cards_transclusions_and_broken_embeds() {
        let root = std::env::temp_dir().join(format!("margen-embeds-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Notes/My Folder")).unwrap();
        fs::create_dir_all(root.join("Assets")).unwrap();
        let png = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/sample-vault/Assets/margen-diagram.png"
        );
        fs::copy(png, root.join("Assets/my diagram.png")).unwrap();
        fs::write(root.join("Assets/paper.pdf"), b"%PDF-1.4").unwrap();
        fs::write(
            root.join("Other.md"),
            "# Intro\n\n## Part\n\nSection text.\n\n## Next\n\nSkipped.\n",
        )
        .unwrap();
        fs::write(
            root.join("Notes/My Folder/Demo.md"),
            "![[my diagram.png]]\n\n![](../../Assets/my%20diagram.png)\n\n![[paper.pdf]]\n\n![[nope.png]]\n\n![x](../../../outside.png)\n\n![[Other#Part]]\n",
        )
        .unwrap();
        let mut state = State::open(vec![root.clone()], true);
        state.open_sync("Notes/My Folder/Demo.md").unwrap();
        for tab in &mut state.panes[0].tabs {
            tab.editor.mode = crate::editor_view::Mode::Reading;
        }
        let mut rt = Runtime::new(state, view, (1500.0, 1400.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let rect = |rt: &Runtime<State>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .map(|element| element.rect)
        };
        let image = rect(&rt, &pane_key(0, "embed-my diagram.png")).expect("wikilink image");
        assert!(image[3] > 100.0, "the image row has the picture's height");
        assert!(rect(&rt, &pane_key(0, "embed-../../Assets/my diagram.png")).is_some());
        let texts: Vec<String> = rt
            .elements()
            .iter()
            .filter_map(|e| e.text.clone())
            .collect();
        assert!(texts.iter().any(|t| t == "paper.pdf"), "pdf card");
        assert!(
            texts.iter().any(|t| t == "nope.png"),
            "missing file stays visible"
        );
        assert!(
            texts.iter().any(|t| t == "../../../outside.png"),
            "escape stays visible"
        );
        assert!(
            texts.iter().any(|t| t.contains("Section text.")),
            "transclusion"
        );
        assert!(
            !texts.iter().any(|t| t.contains("Skipped.")),
            "section ends at the next heading"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn vault(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("margen-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Assets")).unwrap();
        root.canonicalize().unwrap()
    }

    fn adopted(root: &Path) -> Embeds {
        let entries = crate::vault::block_on(core_vault::Storage::list(
            &core_vault::LocalFs::open(root).unwrap(),
        ))
        .unwrap();
        let tree = VaultTree::build_with(
            &entries,
            core_vault::TreeOptions {
                include_attachments: true,
                ..core_vault::TreeOptions::default()
            },
        );
        let mut embeds = Embeds::with_sync(true);
        embeds.adopt(root, &tree);
        embeds
    }

    #[cfg(unix)]
    #[test]
    fn a_file_swapped_for_a_link_out_of_the_vault_is_not_opened() {
        let root = vault("swap");
        let outside = vault("swap-outside");
        fs::write(outside.join("secret.pdf"), b"%PDF secret").unwrap();
        fs::write(root.join("Assets/paper.pdf"), b"%PDF-1.4").unwrap();
        let embeds = adopted(&root);
        assert_eq!(
            embeds.openable("Assets/paper.pdf"),
            Some(root.join("Assets/paper.pdf"))
        );
        fs::remove_file(root.join("Assets/paper.pdf")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.pdf"), root.join("Assets/paper.pdf"))
            .unwrap();
        assert_eq!(embeds.openable("Assets/paper.pdf"), None);
        assert!(read_bounded(&root, "Assets/paper.pdf", 1024).is_none());
        fs::remove_dir_all(root.join("Assets")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("Assets")).unwrap();
        fs::write(outside.join("p.pdf"), b"x").unwrap();
        assert_eq!(embeds.openable("Assets/p.pdf"), None, "linked folder");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn a_vault_root_replaced_by_a_link_is_not_followed() {
        let root = vault("rootswap");
        let other = vault("rootswap-other");
        fs::write(root.join("Assets/p.png"), b"x").unwrap();
        fs::write(other.join("Assets/p.png"), b"y").unwrap();
        let moved = root.with_extension("moved");
        fs::rename(&root, &moved).unwrap();
        std::os::unix::fs::symlink(&other, &root).unwrap();
        assert_eq!(safe_file(&root, "Assets/p.png"), None);
        let _ = fs::remove_file(&root);
        let _ = fs::remove_dir_all(&moved);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn a_file_that_grew_past_the_limit_is_rejected_by_the_read() {
        let root = vault("grow");
        fs::write(root.join("Assets/big.png"), vec![0u8; 100]).unwrap();
        assert_eq!(
            read_bounded(&root, "Assets/big.png", 100).unwrap().len(),
            100
        );
        assert!(read_bounded(&root, "Assets/big.png", 99).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_cache_drops_the_least_recently_used_picture_above_the_budget() {
        let root = vault("lru");
        let png = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/sample-vault/Assets/margen-diagram.png"
        );
        for name in ["a", "b", "c"] {
            fs::copy(png, root.join(format!("Assets/{name}.png"))).unwrap();
        }
        let mut embeds = adopted(&root);
        embeds.budget = 1;
        let Picture::Ready(first) = embeds.picture("Assets/a.png") else {
            panic!("a decodes");
        };
        assert!(matches!(embeds.picture("Assets/b.png"), Picture::Ready(_)));
        let cached = |embeds: &Embeds, name: &str| {
            matches!(
                embeds.store.lock().unwrap().slots.get(name),
                Some(Slot::Image(_))
            )
        };
        assert!(!cached(&embeds, "Assets/a.png"), "a was the oldest");
        assert!(cached(&embeds, "Assets/b.png"));
        assert!(
            first.intrinsic_size().is_some(),
            "a held handle stays valid"
        );
        assert!(matches!(embeds.picture("Assets/a.png"), Picture::Ready(_)));
        assert!(!cached(&embeds, "Assets/b.png"), "b is now the oldest");
        let _ = fs::remove_dir_all(&root);
    }
}
