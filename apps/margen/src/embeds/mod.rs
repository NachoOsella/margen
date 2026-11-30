//! Attachments in the reading view: images, PDFs, audio and note transclusions.
//!
//! Resolution works from the vault listing ([`resolve`]) and file reads run on a task thread
//! through [`LocalFs`], which refuses symlinks, so a note can only show files inside the vault
//! and the UI thread never reads or decodes them.

mod resolve;
mod view;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use core_vault::{LocalFs, Node, Storage, VaultPath, VaultTree};
use rune::{Image, ImageCache, Waker, task};

pub use resolve::Kind;
pub use view::{Target, view};

use resolve::Files;

/// Larger files are not decoded for the reading view.
const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

enum Slot {
    Loading,
    Bytes(Arc<[u8]>),
    /// `announced` flips once the app has been told the decode finished.
    Image {
        image: Image,
        announced: bool,
    },
    Failed,
}

/// What the view sees of an image slot.
pub enum Picture {
    Pending,
    Ready(Image),
    Failed,
}

pub struct Embeds {
    files: Files,
    sizes: HashMap<String, u64>,
    root: PathBuf,
    slots: Arc<Mutex<HashMap<String, Slot>>>,
    dirty: Arc<AtomicBool>,
    waker: Waker,
    cache: ImageCache,
    /// Headless runs and tests load on the calling thread so a snapshot is deterministic.
    sync: bool,
}

impl Default for Embeds {
    fn default() -> Self {
        let waker: Waker = Arc::new(|| {});
        Self {
            files: Files::default(),
            sizes: HashMap::new(),
            root: PathBuf::new(),
            slots: Arc::default(),
            dirty: Arc::default(),
            cache: ImageCache::new(waker.clone()),
            waker,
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
        self.cache = ImageCache::new(waker.clone());
        self.waker = waker;
        self.slots.lock().unwrap().clear();
    }

    /// Replaces the file listing after the vault loads.
    pub fn adopt(&mut self, root: &Path, tree: &VaultTree) {
        let mut paths = Vec::new();
        collect(tree.children(), &mut paths, &mut self.sizes);
        self.files = Files::new(paths);
        self.root = root.to_path_buf();
        self.slots.lock().unwrap().clear();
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

    pub fn absolute(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    /// True when something finished loading or decoding since the last call, so the view reruns.
    pub fn take_dirty(&self) -> bool {
        let mut changed = self.dirty.swap(false, Ordering::AcqRel);
        for slot in self.slots.lock().unwrap().values_mut() {
            if let Slot::Image { image, announced } = slot
                && !*announced
                && image.is_ready()
            {
                *announced = true;
                changed = true;
            }
        }
        changed
    }

    /// The decoded picture for a vault file, starting the read the first time it is asked for.
    pub fn picture(&self, path: &str) -> Picture {
        let mut slots = self.slots.lock().unwrap();
        match slots.get(path) {
            Some(Slot::Loading) => return Picture::Pending,
            Some(Slot::Failed) => return Picture::Failed,
            Some(Slot::Image { image, .. }) => return Picture::Ready(image.clone()),
            Some(Slot::Bytes(bytes)) => {
                let image = self.cache.load(bytes.clone());
                slots.insert(
                    path.to_owned(),
                    Slot::Image {
                        image: image.clone(),
                        announced: false,
                    },
                );
                return Picture::Ready(image);
            }
            None => {}
        }
        if self.sizes.get(path).copied().unwrap_or(0) > MAX_IMAGE_BYTES {
            slots.insert(path.to_owned(), Slot::Failed);
            return Picture::Failed;
        }
        if self.sync {
            drop(slots);
            return match read(&self.root, path) {
                Some(bytes) => {
                    let image = self.cache.load(bytes);
                    // The first decode finishes before the snapshot, not after it.
                    let _ = image.wait();
                    self.slots.lock().unwrap().insert(
                        path.to_owned(),
                        Slot::Image {
                            image: image.clone(),
                            announced: true,
                        },
                    );
                    Picture::Ready(image)
                }
                None => {
                    self.slots
                        .lock()
                        .unwrap()
                        .insert(path.to_owned(), Slot::Failed);
                    Picture::Failed
                }
            };
        }
        slots.insert(path.to_owned(), Slot::Loading);
        drop(slots);
        let (root, key) = (self.root.clone(), path.to_owned());
        let (map, dirty, waker) = (self.slots.clone(), self.dirty.clone(), self.waker.clone());
        let started = task::spawn("margen-embed", {
            let (root, key, map, dirty, waker) =
                (root, key.clone(), map.clone(), dirty.clone(), waker.clone());
            move || {
                let slot = read(&root, &key).map_or(Slot::Failed, Slot::Bytes);
                map.lock().unwrap().insert(key, slot);
                dirty.store(true, Ordering::Release);
                waker();
            }
        });
        if started.is_err() {
            map.lock().unwrap().insert(key, Slot::Failed);
            return Picture::Failed;
        }
        Picture::Pending
    }
}

fn read(root: &Path, path: &str) -> Option<Arc<[u8]>> {
    let vault_path = VaultPath::new(path).ok()?;
    let fs = LocalFs::open(root).ok()?;
    let bytes = crate::vault::block_on(fs.read(&vault_path)).ok()?;
    Some(bytes.into())
}

fn collect(nodes: &[Node], paths: &mut Vec<String>, sizes: &mut HashMap<String, u64>) {
    for node in nodes {
        if node.is_dir {
            collect(&node.children, paths, sizes);
        } else {
            sizes.insert(node.path.as_str().to_owned(), node.size);
            paths.push(node.path.as_str().to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rune::{Env, Runtime};

    use crate::{State, pane_key, view};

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
}
