//! PDF pages in Margen: the viewer tab and the inline preview card.
//!
//! `pdfinfo` reports the page count and the page size, and `pdftoppm` rasterizes one page at a
//! time. Both run on task threads and hand the window an image, so opening a PDF or turning a
//! page never blocks the frame. Pages are keyed by path, page and a quantized resolution under a
//! byte budget, and the least recently drawn page is dropped first, so turning back is instant.
//! Every path is checked against the vault boundary again before a worker starts, so a file that
//! was swapped for a symlink after the listing is refused instead of read.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rune::{
    El, Icon, Image, ImageCache, Key, KeyEvent, Mods, Shadow, Tx, Waker, col, el, icon, row, task,
    text,
};

use crate::i18n::{Msg, fill, t};
use crate::theme::{self, Theme};
use crate::widgets;
use crate::{OpenKind, State, Tab, pane_key, pane_viewport};

/// Decoded pages kept at once, in bytes, before the least recently drawn one goes.
const CACHE_BUDGET: usize = 160 * 1024 * 1024;
/// Pages kept at once, whatever their size, so a huge document cannot hold the cache.
const CACHE_PAGES: usize = 32;
/// Largest PNG a single page may produce.
const MAX_PAGE_BYTES: u64 = 48 * 1024 * 1024;
/// Largest raster a page may decode to: about 48 MB of RGBA, mips aside.
const MAX_PAGE_PIXELS: f32 = 12_000_000.0;
/// Resolution is rounded up to this step, so a small zoom change reuses the page already drawn.
const DPI_STEP: u32 = 48;
const DPI_MIN: u32 = 96;
/// Finest raster the viewer asks poppler for; the pixel cap above bounds memory first.
const DPI_MAX: u32 = 576;
/// Rasters are drawn at twice their point size, which keeps a page crisp on a retina display.
const SUPERSAMPLE: f32 = 2.0;
/// Room the page shadow and the viewport padding need beside a fitted page.
const FIT_INSET: f32 = 96.0;
/// A fitted page never draws wider than this share of its own size, so a tiny page is not
/// rasterized far past the resolution the display can show.
const FIT_MAX_SCALE: f32 = 6.0;
const FIT_MIN_SCALE: f32 = 0.2;
const FIT_MIN_WIDTH: f32 = 240.0;
/// Horizontal padding of the pane viewport around the viewer.
const VIEWPORT_INSET: f32 = 48.0;
/// Width a fitted page assumes before the first layout reports the pane's own.
const FIT_FALLBACK_WIDTH: f32 = 700.0;
/// Zoom stops the toolbar and the keyboard walk through.
const ZOOM_STEPS: [u32; 8] = [50, 75, 100, 125, 150, 200, 250, 300];
/// Height of an inline preview while its page renders.
const EMBED_PLACEHOLDER_HEIGHT: f32 = 150.0;
/// Space the preview keeps between the card's edge and the page.
const EMBED_GUTTER: f32 = 10.0;

static PREV: Icon = Icon {
    name: "margen-pdf-prev",
    view: 16.0,
    body: r#"<path d="M10 4 6 8l4 4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static NEXT: Icon = Icon {
    name: "margen-pdf-next",
    view: 16.0,
    body: r#"<path d="M6 4l4 4-4 4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static PDF: Icon = Icon {
    name: "margen-pdf",
    view: 16.0,
    body: r#"<path d="M4 2.5h5l3 3v8a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M6.5 9h3M6.5 11.5h2" stroke="currentColor" stroke-linecap="round"/>"#,
};

static ADAPT_THEME: Icon = Icon {
    name: "margen-pdf-adapt",
    view: 16.0,
    body: r#"<path d="M12.5 9.8A5 5 0 0 1 6.2 3.5a5 5 0 1 0 6.3 6.3Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};

/// What `pdfinfo` reports about the first page, enough for the toolbar and the fit width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meta {
    pub pages: usize,
    /// First page size in points, before rotation.
    pub size: [f32; 2],
    /// Clockwise page rotation in degrees, a multiple of 90.
    pub rotation: u16,
}

impl Meta {
    /// Dimensions the page draws at: a quarter turn swaps width and height.
    pub fn display_size(&self) -> [f32; 2] {
        if self.rotation % 180 == 90 {
            [self.size[1], self.size[0]]
        } else {
            self.size
        }
    }
}

/// Why a page cannot be shown. The view pairs each with a message and the external-open action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// `pdfinfo` or `pdftoppm` is not installed.
    MissingTools,
    /// The file is not a readable PDF, or produced no image.
    Unreadable,
    /// The path left the vault or crossed a symlink, so it was never read.
    Refused,
}

impl Reason {
    fn text(self) -> Msg {
        match self {
            Reason::MissingTools => Msg::PdfMissingTools,
            Reason::Unreadable => Msg::PdfUnreadable,
            Reason::Refused => Msg::PdfRefused,
        }
    }
}

/// The viewer's answer for a document's metadata.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MetaView {
    Pending,
    Ready(Meta),
    Failed(Reason),
}

/// The viewer's answer for one page at one resolution.
pub enum PageView {
    Pending,
    Ready(Image),
    Failed(Reason),
}

/// How large a page draws: fitted to the pane, or at a fixed share of its own size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    Fit,
    Percent(u32),
}

impl Zoom {
    fn label(self) -> String {
        match self {
            Zoom::Fit => t(Msg::PdfFit).to_owned(),
            Zoom::Percent(percent) => format!("{percent}%"),
        }
    }

    /// The neighbouring zoom stop, staying at the ends.
    fn next(self, delta: isize) -> Zoom {
        let current = match self {
            Zoom::Fit => 100,
            Zoom::Percent(percent) => percent,
        };
        let index = ZOOM_STEPS
            .iter()
            .position(|step| *step >= current)
            .unwrap_or(ZOOM_STEPS.len() - 1);
        let next = if delta > 0 {
            (index + 1).min(ZOOM_STEPS.len() - 1)
        } else {
            index.saturating_sub(1)
        };
        Zoom::Percent(ZOOM_STEPS[next])
    }
}

/// The per-tab state of a PDF viewer.
#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    pub path: String,
    /// 1-based page the viewer shows.
    pub page: usize,
    pub zoom: Zoom,
    /// When true in dark mode, adapts bright white pages to the dark theme (Obsidian-style).
    pub adapt_theme: bool,
}

impl Doc {
    pub fn at(path: &str, page: usize) -> Self {
        Self {
            path: path.to_owned(),
            page: page.max(1),
            zoom: Zoom::Fit,
            adapt_theme: true,
        }
    }

    /// The file name with its extension, as the tab strip shows it.
    pub fn file_name(&self) -> &str {
        file_name(&self.path)
    }

    pub fn title(&self) -> String {
        self.file_name().to_owned()
    }
}

/// True when `path` names a PDF, by the same rule the reading view classifies attachments.
pub fn is_pdf(path: &str) -> bool {
    crate::embeds::Kind::of(path) == crate::embeds::Kind::Pdf
}

/// The 1-based page an embed fragment names, as in `![[paper.pdf#page=3]]`.
pub fn page_of(fragment: Option<&str>) -> Option<usize> {
    let (key, value) = fragment?.trim().split_once('=')?;
    if !key.trim().eq_ignore_ascii_case("page") {
        return None;
    }
    value.trim().parse::<usize>().ok().filter(|page| *page >= 1)
}

/// Reads `pdfinfo`'s report: the page count, the first page size and its rotation.
fn parse_info(report: &str) -> Option<Meta> {
    let mut pages = None;
    let mut size = None;
    let mut rotation = 0;
    for line in report.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "pages" => pages = value.parse::<usize>().ok().filter(|pages| *pages > 0),
            "page size" => size = parse_size(value),
            "page rot" => {
                rotation = value
                    .parse::<u16>()
                    .ok()
                    .filter(|degrees| degrees % 90 == 0)
                    .map_or(0, |degrees| degrees % 360)
            }
            _ => {}
        }
    }
    Some(Meta {
        pages: pages?,
        size: size?,
        rotation,
    })
}

/// `320 x 200 pts`, or `612 x 792 pts (letter)`.
fn parse_size(value: &str) -> Option<[f32; 2]> {
    let mut parts = value.split_whitespace();
    let width = parts.next()?.parse::<f32>().ok()?;
    if !parts.next()?.eq_ignore_ascii_case("x") {
        return None;
    }
    let height = parts.next()?.parse::<f32>().ok()?;
    (width > 0.0 && height > 0.0).then_some([width, height])
}

/// The viewer's tools, so a test can point at a program that is not installed.
#[derive(Clone, Debug)]
struct Tools {
    info: String,
    render: String,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            info: "pdfinfo".to_owned(),
            render: "pdftoppm".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PageKey {
    path: String,
    page: usize,
    dpi: u32,
    adapted: bool,
}

struct Page {
    image: Image,
    /// Larger of the encoded and decoded sizes, counted against the budget.
    bytes: usize,
    used: u64,
}

enum PageSlot {
    Loading,
    Ready(Page),
    Failed(Reason),
}

#[derive(Default)]
struct Store {
    metas: HashMap<String, MetaState>,
    pages: HashMap<PageKey, PageSlot>,
    clock: u64,
    changed: bool,
}

#[derive(Clone, Copy)]
enum MetaState {
    Loading,
    Ready(Meta),
    Failed(Reason),
}

impl Store {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn insert_page(&mut self, key: PageKey, image: Image, encoded: usize) {
        let used = self.tick();
        self.pages.insert(
            key,
            PageSlot::Ready(Page {
                image,
                bytes: encoded,
                used,
            }),
        );
        self.evict();
    }

    /// Drops least recently drawn pages until both the byte budget and the page cap hold. A
    /// handle a view still holds stays valid: the drawn element owns its own reference.
    fn evict(&mut self) {
        loop {
            let mut total = 0;
            let mut count = 0;
            let mut oldest: Option<(&PageKey, u64)> = None;
            for (key, slot) in &mut self.pages {
                let PageSlot::Ready(page) = slot else {
                    continue;
                };
                page.bytes = page.bytes.max(page.image.decoded_bytes());
                total += page.bytes;
                count += 1;
                if oldest.is_none_or(|(_, used)| page.used < used) {
                    oldest = Some((key, page.used));
                }
            }
            if count <= CACHE_PAGES && total <= CACHE_BUDGET {
                return;
            }
            let Some((victim, _)) = oldest else {
                return;
            };
            let victim = victim.clone();
            self.pages.remove(&victim);
        }
    }
}

/// Pages and metadata for the whole app, shared by viewer tabs and inline previews.
pub struct Viewer {
    root: PathBuf,
    store: Arc<Mutex<Store>>,
    images: Arc<ImageCache>,
    waker: Waker,
    tools: Tools,
    sync: bool,
    /// Page the reader chose for an inline preview card, by the card's key.
    inline: HashMap<String, usize>,
    /// Whether an inline preview card adapts bright pages to dark mode (defaults to true).
    inline_adapt: HashMap<String, bool>,
}

impl Default for Viewer {
    fn default() -> Self {
        let waker: Waker = Arc::new(|| {});
        Self {
            root: PathBuf::new(),
            store: Arc::default(),
            images: Arc::new(ImageCache::new(waker.clone())),
            waker,
            tools: Tools::default(),
            sync: false,
            inline: HashMap::new(),
            inline_adapt: HashMap::new(),
        }
    }
}

impl Viewer {
    /// Headless runs and tests render on the calling thread, so a snapshot is deterministic.
    pub fn with_sync(sync: bool) -> Self {
        Self {
            sync,
            ..Self::default()
        }
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.images = Arc::new(ImageCache::new(waker.clone()));
        self.waker = waker;
        *self.store.lock().unwrap() = Store::default();
    }

    /// Points the viewer at a vault root and drops every cached page.
    pub fn adopt(&mut self, root: &Path) {
        self.root = root.to_path_buf();
        *self.store.lock().unwrap() = Store::default();
        self.inline.clear();
        self.inline_adapt.clear();
    }

    /// True when a page or a metadata report finished since the last call, so the view reruns.
    pub fn take_dirty(&self) -> bool {
        std::mem::take(&mut self.store.lock().unwrap().changed)
    }

    /// The page the reader chose for the inline card `key`, else `fallback`.
    pub fn inline_page(&self, key: &str, fallback: usize) -> usize {
        self.inline.get(key).copied().unwrap_or(fallback).max(1)
    }

    pub fn set_inline_page(&mut self, key: &str, page: usize) {
        self.inline.insert(key.to_owned(), page.max(1));
    }

    pub fn inline_adapted(&self, key: &str) -> bool {
        self.inline_adapt.get(key).copied().unwrap_or(true)
    }

    pub fn toggle_inline_adapt(&mut self, key: &str) {
        let next = !self.inline_adapted(key);
        self.inline_adapt.insert(key.to_owned(), next);
    }

    /// Page count and size for `path`, starting the `pdfinfo` run the first time it is asked for.
    pub fn meta(&self, path: &str) -> MetaView {
        {
            let mut store = self.store.lock().unwrap();
            match store.metas.get(path) {
                Some(MetaState::Loading) => return MetaView::Pending,
                Some(MetaState::Ready(meta)) => return MetaView::Ready(*meta),
                Some(MetaState::Failed(reason)) => return MetaView::Failed(*reason),
                None => {}
            }
            if self.sync {
                drop(store);
                self.info_job(path).run();
                return self.meta_now(path);
            }
            store.metas.insert(path.to_owned(), MetaState::Loading);
        }
        let job = self.info_job(path);
        if task::spawn("margen-pdf-info", move || job.run()).is_err() {
            self.fail_meta(path, Reason::Unreadable);
            return MetaView::Failed(Reason::Unreadable);
        }
        MetaView::Pending
    }

    /// The raster of `page` at `dpi`, starting the `pdftoppm` run the first time it is asked for.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn page(&self, path: &str, page: usize, dpi: u32) -> PageView {
        self.page_styled(path, page, dpi, false)
    }

    /// Like [`Self::page`], optionally adapting bright white PDF pages to dark mode.
    pub fn page_styled(&self, path: &str, page: usize, dpi: u32, adapted: bool) -> PageView {
        let key = PageKey {
            path: path.to_owned(),
            page,
            dpi,
            adapted,
        };
        {
            let mut store = self.store.lock().unwrap();
            let used = store.tick();
            match store.pages.get_mut(&key) {
                Some(PageSlot::Loading) => return PageView::Pending,
                Some(PageSlot::Failed(reason)) => return PageView::Failed(*reason),
                Some(PageSlot::Ready(page)) => {
                    page.used = used;
                    return PageView::Ready(page.image.clone());
                }
                None => {}
            }
            if self.sync {
                drop(store);
                self.page_job(path, page, dpi, adapted, true).run();
                return self.page_now(&key);
            }
            store.pages.insert(key.clone(), PageSlot::Loading);
        }
        let job = self.page_job(path, page, dpi, adapted, false);
        if task::spawn("margen-pdf-page", move || job.run()).is_err() {
            self.store
                .lock()
                .unwrap()
                .pages
                .insert(key, PageSlot::Failed(Reason::Unreadable));
            return PageView::Failed(Reason::Unreadable);
        }
        PageView::Pending
    }

    fn meta_now(&self, path: &str) -> MetaView {
        match self.store.lock().unwrap().metas.get(path) {
            Some(MetaState::Ready(meta)) => MetaView::Ready(*meta),
            Some(MetaState::Failed(reason)) => MetaView::Failed(*reason),
            _ => MetaView::Pending,
        }
    }

    fn page_now(&self, key: &PageKey) -> PageView {
        match self.store.lock().unwrap().pages.get(key) {
            Some(PageSlot::Ready(page)) => PageView::Ready(page.image.clone()),
            Some(PageSlot::Failed(reason)) => PageView::Failed(*reason),
            _ => PageView::Pending,
        }
    }

    fn fail_meta(&self, path: &str, reason: Reason) {
        self.store
            .lock()
            .unwrap()
            .metas
            .insert(path.to_owned(), MetaState::Failed(reason));
    }

    fn info_job(&self, path: &str) -> InfoJob {
        InfoJob {
            root: self.root.clone(),
            path: path.to_owned(),
            tool: self.tools.info.clone(),
            store: self.store.clone(),
            waker: self.waker.clone(),
        }
    }

    fn page_job(&self, path: &str, page: usize, dpi: u32, adapted: bool, wait: bool) -> PageJob {
        PageJob {
            root: self.root.clone(),
            path: path.to_owned(),
            page,
            dpi,
            adapted,
            tool: self.tools.render.clone(),
            store: self.store.clone(),
            images: self.images.clone(),
            waker: self.waker.clone(),
            wait,
        }
    }
}

struct InfoJob {
    root: PathBuf,
    path: String,
    tool: String,
    store: Arc<Mutex<Store>>,
    waker: Waker,
}

impl InfoJob {
    fn run(self) {
        let state = match crate::embeds::safe_file(&self.root, &self.path) {
            None => MetaState::Failed(Reason::Refused),
            Some(absolute) => match inspect(&self.tool, &absolute) {
                Ok(meta) => MetaState::Ready(meta),
                Err(reason) => MetaState::Failed(reason),
            },
        };
        let mut store = self.store.lock().unwrap();
        store.metas.insert(self.path, state);
        store.changed = true;
        drop(store);
        (self.waker)();
    }
}

struct PageJob {
    root: PathBuf,
    path: String,
    page: usize,
    dpi: u32,
    adapted: bool,
    tool: String,
    store: Arc<Mutex<Store>>,
    images: Arc<ImageCache>,
    waker: Waker,
    /// Blocks until the image decodes, for deterministic headless snapshots.
    wait: bool,
}

impl PageJob {
    fn run(self) {
        let key = PageKey {
            path: self.path.clone(),
            page: self.page,
            dpi: self.dpi,
            adapted: self.adapted,
        };
        let rendered = crate::embeds::safe_file(&self.root, &self.path)
            .ok_or(Reason::Refused)
            .and_then(|absolute| {
                if self.adapted {
                    let (width, height, rgba) =
                        rasterize_adapted(&self.tool, &absolute, self.page, self.dpi)?;
                    let encoded = rgba.len();
                    let image = self.images.rgba(width, height, rgba);
                    if self.wait {
                        image.wait().map_err(|_| Reason::Unreadable)?;
                    }
                    Ok((image, encoded))
                } else {
                    let bytes = rasterize(&self.tool, &absolute, self.page, self.dpi)?;
                    let encoded = bytes.len();
                    let image = self.images.load(bytes);
                    if self.wait {
                        image.wait().map_err(|_| Reason::Unreadable)?;
                    }
                    Ok((image, encoded))
                }
            });
        let mut store = self.store.lock().unwrap();
        match rendered {
            Ok((image, encoded)) => store.insert_page(key, image, encoded),
            Err(reason) => {
                store.pages.insert(key, PageSlot::Failed(reason));
            }
        }
        store.changed = true;
        drop(store);
        (self.waker)();
    }
}

/// Runs `pdfinfo` over a confined file. Only the tool's report is read; the file itself is
/// opened by the tool, which is why the path is canonicalized first.
fn inspect(tool: &str, path: &Path) -> Result<Meta, Reason> {
    let output = Command::new(tool)
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                Reason::MissingTools
            } else {
                Reason::Unreadable
            }
        })?;
    if !output.status.success() {
        return Err(Reason::Unreadable);
    }
    parse_info(&String::from_utf8_lossy(&output.stdout)).ok_or(Reason::Unreadable)
}

/// Rasterizes one page into a PNG in the system temp folder, reads it and deletes it. Poppler
/// writes image files only, so the page never passes through the vault.
fn rasterize(tool: &str, path: &Path, page: usize, dpi: u32) -> Result<Vec<u8>, Reason> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stem = std::env::temp_dir().join(format!(
        "margen-pdf-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let output = Command::new(tool)
        .args([
            "-png",
            "-r",
            &dpi.to_string(),
            "-f",
            &page.to_string(),
            "-l",
            &page.to_string(),
            "-singlefile",
        ])
        .arg(path)
        .arg(&stem)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                Reason::MissingTools
            } else {
                Reason::Unreadable
            }
        })?;
    let file = stem.with_extension("png");
    let bytes = fs::read(&file);
    let _ = fs::remove_file(&file);
    let bytes = bytes.map_err(|_| Reason::Unreadable)?;
    let produced = output.status.success() && !bytes.is_empty() && bytes.starts_with(b"\x89PNG");
    let fits = (bytes.len() as u64) <= MAX_PAGE_BYTES;
    (produced && fits)
        .then_some(bytes)
        .ok_or(Reason::Unreadable)
}

/// Rasterizes one page as binary PPM (`P6`) and adapts its luminance to the dark Material Gruvbox
/// paper/ink ramp while preserving original hues (matching Obsidian's "Adapt to theme").
fn rasterize_adapted(
    tool: &str,
    path: &Path,
    page: usize,
    dpi: u32,
) -> Result<(u32, u32, Vec<u8>), Reason> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stem = std::env::temp_dir().join(format!(
        "margen-pdf-dark-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let output = Command::new(tool)
        .args([
            "-r",
            &dpi.to_string(),
            "-f",
            &page.to_string(),
            "-l",
            &page.to_string(),
            "-singlefile",
        ])
        .arg(path)
        .arg(&stem)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                Reason::MissingTools
            } else {
                Reason::Unreadable
            }
        })?;
    let file = stem.with_extension("ppm");
    let bytes = fs::read(&file);
    let _ = fs::remove_file(&file);
    let bytes = bytes.map_err(|_| Reason::Unreadable)?;
    if !output.status.success() || bytes.is_empty() || (bytes.len() as u64) > MAX_PAGE_BYTES * 2 {
        return Err(Reason::Unreadable);
    }
    let (width, height, rgb) = parse_ppm(&bytes).ok_or(Reason::Unreadable)?;
    Ok((width, height, adapt_gruvbox_dark(rgb)))
}

fn next_ppm_token<'a>(bytes: &'a [u8], idx: &mut usize) -> Option<&'a [u8]> {
    while *idx < bytes.len() {
        match bytes[*idx] {
            b' ' | b'\t' | b'\r' | b'\n' => *idx += 1,
            b'#' => {
                while *idx < bytes.len() && bytes[*idx] != b'\n' {
                    *idx += 1;
                }
            }
            _ => break,
        }
    }
    let start = *idx;
    while *idx < bytes.len() && !matches!(bytes[*idx], b' ' | b'\t' | b'\r' | b'\n' | b'#') {
        *idx += 1;
    }
    (start < *idx).then_some(&bytes[start..*idx])
}

/// Parses a binary PPM (`P6`) image into `(width, height, rgb_slice)`.
fn parse_ppm(bytes: &[u8]) -> Option<(u32, u32, &[u8])> {
    let mut i = 0usize;
    if next_ppm_token(bytes, &mut i)? != b"P6" {
        return None;
    }
    let width: u32 = std::str::from_utf8(next_ppm_token(bytes, &mut i)?)
        .ok()?
        .parse()
        .ok()?;
    let height: u32 = std::str::from_utf8(next_ppm_token(bytes, &mut i)?)
        .ok()?
        .parse()
        .ok()?;
    let maxval: u32 = std::str::from_utf8(next_ppm_token(bytes, &mut i)?)
        .ok()?
        .parse()
        .ok()?;
    if width == 0 || height == 0 || maxval != 255 {
        return None;
    }
    // Exactly one whitespace byte separates maxval from the binary raster.
    if i >= bytes.len() || !bytes[i].is_ascii_whitespace() {
        return None;
    }
    i += 1;
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(3)?;
    if bytes.len().saturating_sub(i) < expected {
        return None;
    }
    Some((width, height, &bytes[i..i + expected]))
}

/// Maps light PDF pages onto Material Gruvbox dark paper (`#242525`) and warm parchment ink
/// (`#d4be98`) while keeping chromatic accents recognizable.
fn adapt_gruvbox_dark(rgb: &[u8]) -> Vec<u8> {
    const PAPER: [f32; 3] = [36.0 / 255.0, 37.0 / 255.0, 37.0 / 255.0]; // #242525
    const INK: [f32; 3] = [212.0 / 255.0, 190.0 / 255.0, 152.0 / 255.0]; // #d4be98
    const CHROMA: f32 = 0.85;
    let mut out = Vec::with_capacity((rgb.len() / 3) * 4);
    for px in rgb.as_chunks::<3>().0 {
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let t = (1.0 - lum).clamp(0.0, 1.0);
        let nr = (PAPER[0] + (INK[0] - PAPER[0]) * t + (r - lum) * CHROMA).clamp(0.0, 1.0);
        let ng = (PAPER[1] + (INK[1] - PAPER[1]) * t + (g - lum) * CHROMA).clamp(0.0, 1.0);
        let nb = (PAPER[2] + (INK[2] - PAPER[2]) * t + (b - lum) * CHROMA).clamp(0.0, 1.0);
        out.push((nr * 255.0 + 0.5) as u8);
        out.push((ng * 255.0 + 0.5) as u8);
        out.push((nb * 255.0 + 0.5) as u8);
        out.push(255);
    }
    out
}

fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// How large the page draws. `1.0` is one point per PDF point.
fn scale_for(doc: &Doc, meta: Option<Meta>, pane_width: f32) -> f32 {
    let size = meta.map_or([612.0, 792.0], |meta| meta.display_size());
    match doc.zoom {
        Zoom::Fit => {
            let available = if pane_width > 0.0 {
                (pane_width - FIT_INSET).max(FIT_MIN_WIDTH)
            } else {
                FIT_FALLBACK_WIDTH
            };
            (available / size[0].max(1.0)).clamp(FIT_MIN_SCALE, FIT_MAX_SCALE)
        }
        Zoom::Percent(percent) => percent.max(10) as f32 / 100.0,
    }
}

/// The quantization step between caches.
fn bucket(scale: f32, size: [f32; 2]) -> u32 {
    let area = (size[0].max(1.0) * size[1].max(1.0)).max(1.0);
    let ceiling = (MAX_PAGE_PIXELS / area).sqrt() * 72.0;
    let wanted = (72.0 * scale * SUPERSAMPLE)
        .min(ceiling)
        .clamp(DPI_MIN as f32, DPI_MAX as f32);
    let stepped = (wanted / DPI_STEP as f32).ceil().max(1.0) as u32 * DPI_STEP;
    stepped.clamp(DPI_MIN, DPI_MAX)
}

/// Sends the confined file to the system's PDF reader, reporting a failure as a notice.
pub(crate) fn open_external(state: &mut State, path: &str, tx: &mut Tx) {
    let opened = state
        .embeds
        .openable(path)
        .is_some_and(|absolute| tx.open_path(absolute).is_ok());
    if !opened {
        state.show_notice(fill(Msg::CouldNotOpenTarget, path));
    }
}

impl State {
    /// The PDF the pane's active tab shows.
    pub(crate) fn pdf_doc(&self, pane: usize) -> Option<&Doc> {
        self.panes.get(pane)?.active_tab().pdf.as_ref()
    }

    fn pdf_doc_mut(&mut self, pane: usize) -> Option<&mut Doc> {
        let pane_state = self.panes.get_mut(pane)?;
        let active = pane_state.active;
        pane_state.tabs.get_mut(active)?.pdf.as_mut()
    }

    /// Turns the page `delta` steps and keeps the new page in view.
    pub(crate) fn pdf_step(&mut self, pane: usize, delta: isize, tx: &mut Tx) {
        let Some(doc) = self.pdf_doc(pane).cloned() else {
            return;
        };
        let MetaView::Ready(meta) = self.pdf.meta(&doc.path) else {
            return;
        };
        let next = doc
            .page
            .saturating_add_signed(delta)
            .clamp(1, meta.pages.max(1));
        if next == doc.page {
            return;
        }
        if let Some(doc) = self.pdf_doc_mut(pane) {
            doc.page = next;
        }
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
    }

    pub(crate) fn pdf_set_zoom(&mut self, pane: usize, zoom: Zoom) {
        if let Some(doc) = self.pdf_doc_mut(pane) {
            doc.zoom = zoom;
        }
    }

    pub(crate) fn pdf_toggle_adapt_theme(&mut self, pane: usize) {
        if let Some(doc) = self.pdf_doc_mut(pane) {
            doc.adapt_theme = !doc.adapt_theme;
        }
    }

    /// Opens a PDF in a viewer tab: a new one, or the active tab of `pane`.
    pub(crate) fn open_pdf(
        &mut self,
        pane: usize,
        path: &str,
        page: Option<usize>,
        tx: &mut Tx,
        new_tab: bool,
    ) {
        if pane >= self.panes.len() {
            return;
        }
        self.active_pane = pane;
        let kind = if new_tab {
            OpenKind::NewTab
        } else {
            OpenKind::Replace
        };
        let heading = page.map(|page| format!("page={}", page.max(1)));
        self.navigate(pane, path, heading.as_deref(), kind, tx, None);
    }

    /// The navigation target of `navigate_now` when `path` names a PDF. The tab keeps its history
    /// and its zoom; a page in `heading` wins over the page the tab already shows.
    pub(crate) fn open_pdf_tab(
        &mut self,
        pane: usize,
        tab_index: usize,
        path: &str,
        heading: Option<&str>,
        kind: OpenKind,
        tx: &mut Tx,
    ) {
        if pane >= self.panes.len() || tab_index >= self.panes[pane].tabs.len() {
            return;
        }
        let requested = page_of(heading);
        let step = match kind {
            OpenKind::History(step) => Some(step),
            _ => None,
        };
        self.next_request += 1;
        let tab = &mut self.panes[pane].tabs[tab_index];
        let current = tab.pdf.as_ref().filter(|doc| doc.path == path).cloned();
        tab.graph = false;
        tab.note = None;
        tab.request = 0;
        tab.pending = None;
        let page = requested
            .or_else(|| current.as_ref().map(|doc| doc.page))
            .unwrap_or(1)
            .max(1);
        tab.pdf = Some(Doc {
            page,
            ..current.unwrap_or_else(|| Doc::at(path, page))
        });
        match step {
            Some(step) => {
                let len = tab.history.len();
                if len > 0 {
                    tab.history_index = step.min(len - 1);
                }
            }
            None => {
                let entry = crate::HistoryEntry {
                    path: path.to_owned(),
                    heading: heading.map(str::to_owned),
                    scroll: 0.0,
                };
                let at = tab
                    .history
                    .get(tab.history_index)
                    .map(|entry| entry.path.as_str());
                if tab.history.is_empty() {
                    tab.history.push(entry);
                    tab.history_index = 0;
                } else if at != Some(path) {
                    tab.history.truncate(tab.history_index + 1);
                    tab.history.push(entry);
                    tab.history_index = tab.history.len() - 1;
                }
            }
        }
        self.note_opened(path);
        self.error = None;
        self.loading = false;
        self.sync_editors();
        self.expand_ancestors(path);
        self.more_menu = None;
        self.tab_menu = None;
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
        tx.focus(pane_viewport(pane), true);
        self.reveal_active_tab(pane, tx);
    }
}

/// Arrow keys turn pages while the viewer tab has focus; Page Up and Page Down do the same.
pub fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods != Mods::default() {
        return false;
    }
    let Some(pane) = tx.focused().and_then(pane_of_focus) else {
        return false;
    };
    if state.pdf_doc(pane).is_none() {
        return false;
    }
    match event.key {
        Key::Left | Key::PageUp => {
            state.pdf_step(pane, -1, tx);
            true
        }
        Key::Right | Key::PageDown => {
            state.pdf_step(pane, 1, tx);
            true
        }
        _ => false,
    }
}

/// The pane a focused key belongs to: any of the viewer's own controls, or the pane's tab panel.
fn pane_of_focus(key: &str) -> Option<usize> {
    let rest = key.strip_prefix("pane:")?;
    let (index, rest) = rest.split_once(':')?;
    let pane = index.parse::<usize>().ok()?;
    (rest.starts_with("pdf-") || rest == "note-viewport").then_some(pane)
}

/// The viewer tab: a toolbar over a centered page on the pane's surface.
pub fn view(theme: &Theme, state: &State, pane: usize, tab: &Tab) -> El {
    let Some(doc) = &tab.pdf else {
        return el();
    };
    let meta = state.pdf.meta(&doc.path);
    let ready = match meta {
        MetaView::Ready(meta) => Some(meta),
        _ => None,
    };
    let pages = ready.map_or(0, |meta| meta.pages);
    let page = doc.page.clamp(1, pages.max(1));
    let width = state.panes.get(pane).map_or(0.0, |pane| pane.width);
    let scale = scale_for(doc, ready, width);
    let size = ready.map_or([612.0, 792.0], |meta| meta.display_size());
    let dpi = bucket(scale, size);
    let drawn_width = (size[0] * scale).max(1.0);
    let drawn_height = (size[1] * scale).max(1.0);
    // The viewport scrolls both ways, so `w_full` alone would size the view to its widest
    // child, the untruncated title. Once the pane has reported its width the view takes the
    // pane's room, or the zoomed page's width when that is wider.
    let mut view = col().key(pane_key(pane, "pdf-view"));
    view = if width > 0.0 {
        view.w((width - VIEWPORT_INSET).max(drawn_width))
    } else {
        view.w_full()
    };
    view.gap(12.0)
        .items_center()
        .child(toolbar(theme, pane, doc, pages, page))
        .child(canvas(
            theme,
            state,
            pane,
            doc,
            meta,
            page,
            pages,
            dpi,
            drawn_width,
            drawn_height,
        ))
}

fn toolbar(theme: &Theme, pane: usize, doc: &Doc, pages: usize, page: usize) -> El {
    let zoom = doc.zoom;
    let adapted = theme.dark && doc.adapt_theme;
    let group_fill = if theme.dark {
        theme.code_bg.alpha(0.55)
    } else {
        theme.track
    };
    let mut controls = row()
        .key(pane_key(pane, "pdf-toolbar"))
        .role("toolbar")
        .label(t(Msg::PdfViewer))
        .w_full()
        .items_center()
        // A narrow pane moves the trailing controls to a second line instead of pushing them
        // past its edge.
        .flex_wrap()
        .gap(6.0)
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.border)
        .child(icon(&PDF, 15.0).color(theme.badge_ink))
        .child(
            // No width of its own: the title takes what the controls leave and truncates.
            row().w(0.0).grow(1.0).min_w(0.0).child(
                text(doc.title())
                    .font(theme.ui(500.0))
                    .color(theme.text_normal)
                    .truncate(),
            ),
        )
        .child(
            row()
                .items_center()
                .gap(2.0)
                .px(3.0)
                .py(2.0)
                .radius(5.0)
                .fill(group_fill)
                .border(1.0, theme.border)
                .child(
                    step_button(
                        theme,
                        pane_key(pane, "pdf-prev"),
                        t(Msg::PdfPreviousPage),
                        &PREV,
                        page > 1,
                        move |state: &mut State, tx: &mut Tx| state.pdf_step(pane, -1, tx),
                    )
                    .help_keys(["←"]),
                )
                .child(
                    el().key(pane_key(pane, "pdf-page-count"))
                        .role("status")
                        .label(counter(page, pages))
                        .px(6.0)
                        .center()
                        .child(
                            text(counter(page, pages))
                                .font(theme.ui_small(500.0))
                                .color(theme.text_normal)
                                .nowrap(),
                        ),
                )
                .child(
                    step_button(
                        theme,
                        pane_key(pane, "pdf-next"),
                        t(Msg::PdfNextPage),
                        &NEXT,
                        pages > 0 && page < pages,
                        move |state: &mut State, tx: &mut Tx| state.pdf_step(pane, 1, tx),
                    )
                    .help_keys(["→"]),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(1.0)
                .px(3.0)
                .py(2.0)
                .radius(5.0)
                .fill(group_fill)
                .border(1.0, theme.border)
                .child(zoom_button(
                    theme,
                    pane_key(pane, "pdf-zoom-out"),
                    "−",
                    t(Msg::PdfZoomOut),
                    move |state: &mut State, _: &mut Tx| state.pdf_set_zoom(pane, zoom.next(-1)),
                ))
                .child(zoom_button(
                    theme,
                    pane_key(pane, "pdf-zoom"),
                    &zoom.label(),
                    t(Msg::PdfFitWidth),
                    move |state: &mut State, _: &mut Tx| state.pdf_set_zoom(pane, Zoom::Fit),
                ))
                .child(zoom_button(
                    theme,
                    pane_key(pane, "pdf-zoom-in"),
                    "+",
                    t(Msg::PdfZoomIn),
                    move |state: &mut State, _: &mut Tx| state.pdf_set_zoom(pane, zoom.next(1)),
                )),
        );
    if theme.dark {
        controls = controls.child(adapt_button(
            theme,
            pane_key(pane, "pdf-adapt"),
            adapted,
            move |state: &mut State, _: &mut Tx| state.pdf_toggle_adapt_theme(pane),
        ));
    }
    let path = doc.path.clone();
    controls = controls.child(
        widgets::ghost_button(
            theme,
            pane_key(pane, "pdf-external"),
            t(Msg::PdfOpenExternally),
        )
        .label(t(Msg::PdfOpenExternally))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| open_external(state, &path, tx)),
    );
    controls
}

fn adapt_button(
    theme: &Theme,
    key: String,
    active: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let tip = if active {
        t(Msg::PdfOriginalColors)
    } else {
        t(Msg::PdfAdaptTheme)
    };
    el().key(key)
        .role("button")
        .label(tip)
        .help(tip)
        .size(26.0, 26.0)
        .radius(5.0)
        .center()
        .fill(if active {
            theme.accent_soft
        } else {
            rune::Color::TRANSPARENT
        })
        .border(
            1.0,
            if active {
                theme.accent.alpha(0.35)
            } else {
                theme.border
            },
        )
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.94)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press_tx(on_press)
        .child(icon(&ADAPT_THEME, 14.0).color(if active {
            theme.accent
        } else {
            theme.text_muted
        }))
}

fn counter(page: usize, pages: usize) -> String {
    if pages == 0 {
        format!("{page} / …")
    } else {
        format!("{page} / {pages}")
    }
}

fn step_button(
    theme: &Theme,
    key: String,
    label: &str,
    glyph: &'static Icon,
    enabled: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut button = el()
        .key(key)
        .role("button")
        .label(label)
        .help(label)
        .size(24.0, 24.0)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(rune::Color::TRANSPARENT)
        .child(icon(glyph, 16.0).color(if enabled {
            theme.text_muted
        } else {
            theme.text_faint
        }));
    if enabled {
        button = button
            .focusable(true)
            .hover_fill(theme.item_hover)
            .press_fill(theme.item_active)
            .press_scale(0.94)
            .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
            .on_press_tx(on_press);
    } else {
        button = button.disabled(true);
    }
    button
}

fn zoom_button(
    theme: &Theme,
    key: String,
    text_label: &str,
    label: &str,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    widgets::ghost_button(theme, key, text_label)
        .label(label)
        .help(label)
        .on_press_tx(on_press)
}

#[allow(clippy::too_many_arguments)]
fn canvas(
    theme: &Theme,
    state: &State,
    pane: usize,
    doc: &Doc,
    meta: MetaView,
    page: usize,
    pages: usize,
    dpi: u32,
    width: f32,
    height: f32,
) -> El {
    let page_key = pane_key(pane, "pdf-page");
    let body = match meta {
        MetaView::Failed(reason) => unavailable(theme, pane, &doc.path, reason),
        MetaView::Pending => placeholder(theme, width, height, Msg::PdfLoadingPage),
        MetaView::Ready(_) => {
            match state
                .pdf
                .page_styled(&doc.path, page, dpi, theme.dark && doc.adapt_theme)
            {
                PageView::Ready(image) => {
                    let focus = page_key.clone();
                    el().key(page_key)
                        .role("img")
                        .label(format!("{} {}", t(Msg::PdfPage), counter(page, pages)))
                        .focusable(true)
                        .no_focus_ring()
                        .w(width)
                        .radius(4.0)
                        .border(1.0, theme.border)
                        .focus_border(theme.accent)
                        .box_shadow(page_shadow(theme))
                        .pixels(image.pixels())
                        .on_press_tx(move |_state: &mut State, tx: &mut Tx| {
                            tx.focus(focus.clone(), true);
                        })
                }
                PageView::Pending => placeholder(theme, width, height, Msg::PdfLoadingPage),
                PageView::Failed(reason) => unavailable(theme, pane, &doc.path, reason),
            }
        }
    };
    row()
        .w_full()
        .justify_center()
        .items_center()
        .pb(24.0)
        .child(body)
}

fn page_shadow(theme: &Theme) -> Shadow {
    Shadow {
        x: 0.0,
        y: 6.0,
        blur: 20.0,
        spread: 0.0,
        color: theme.shadow,
        inset: false,
    }
}

fn placeholder(theme: &Theme, width: f32, height: f32, message: Msg) -> El {
    el().w(width)
        .h(height)
        .radius(3.0)
        .fill(theme.bg_secondary)
        .border(1.0, theme.border)
        .center()
        .child(
            text(t(message))
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .nowrap(),
        )
}

/// What a viewer or a preview card shows when a page cannot be produced: why, and the external
/// reader as the way out.
fn unavailable(theme: &Theme, pane: usize, path: &str, reason: Reason) -> El {
    let target = path.to_owned();
    col()
        .key(pane_key(pane, "pdf-unavailable"))
        .items_center()
        .gap(10.0)
        .px(24.0)
        .py(28.0)
        .child(icon(&PDF, 30.0).color(theme.text_faint))
        .child(
            text(t(reason.text()))
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .max_w(420.0)
                .wrap(),
        )
        .child(
            widgets::ghost_button(
                theme,
                pane_key(pane, "pdf-unavailable-external"),
                t(Msg::PdfOpenExternally),
            )
            .label(t(Msg::PdfOpenExternally))
            .on_press_tx(move |state: &mut State, tx: &mut Tx| open_external(state, &target, tx)),
        )
}

/// The inline card `![[paper.pdf]]` and `![[paper.pdf#page=N]]` draw in the reading view.
pub fn embed(
    theme: &Theme,
    state: &State,
    pane: usize,
    key: String,
    path: &str,
    heading: Option<&str>,
    size: Option<&str>,
) -> El {
    let wanted = page_of(heading).unwrap_or(1);
    let meta = state.pdf.meta(path);
    let pages = match meta {
        MetaView::Ready(meta) => meta.pages,
        _ => 0,
    };
    let page = state.pdf.inline_page(&key, wanted).clamp(1, pages.max(1));
    let adapted = theme.dark && state.pdf.inline_adapted(&key);
    let width = embed_width(theme, size);
    let stage = if theme.dark {
        theme::hex("#161819")
    } else {
        theme.bg_secondary
    };
    let body = match meta {
        MetaView::Failed(reason) => col().w_full().px(EMBED_GUTTER).py(12.0).child(
            text(t(reason.text()))
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .wrap(),
        ),
        MetaView::Pending => {
            placeholder(theme, width, EMBED_PLACEHOLDER_HEIGHT, Msg::PdfLoadingPage).my(12.0)
        }
        MetaView::Ready(meta) => {
            let size = meta.display_size();
            let dpi = bucket(width / size[0].max(1.0), size);
            match state.pdf.page_styled(path, page, dpi, adapted) {
                PageView::Ready(image) => row()
                    .w_full()
                    .justify_center()
                    .px(EMBED_GUTTER)
                    .py(12.0)
                    .child(
                        el().key(format!("{key}:page"))
                            .role("img")
                            .label(format!("{} {}", t(Msg::PdfPage), counter(page, pages)))
                            .w(width)
                            .radius(4.0)
                            .border(1.0, theme.border)
                            .box_shadow(page_shadow(theme))
                            .pixels(image.pixels()),
                    ),
                PageView::Pending => {
                    placeholder(theme, width, EMBED_PLACEHOLDER_HEIGHT, Msg::PdfLoadingPage)
                        .my(12.0)
                }
                PageView::Failed(reason) => col().w_full().px(EMBED_GUTTER).py(12.0).child(
                    text(t(reason.text()))
                        .font(theme.ui(400.0))
                        .color(theme.text_muted)
                        .wrap(),
                ),
            }
        }
    };
    col()
        .key(key.clone())
        .w_full()
        .items_center()
        .gap(0.0)
        .border(1.0, theme.border)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(stage)
        .child(preview_header(
            theme, pane, &key, path, page, pages, adapted,
        ))
        .child(body)
}

fn preview_header(
    theme: &Theme,
    pane: usize,
    key: &str,
    path: &str,
    page: usize,
    pages: usize,
    adapted: bool,
) -> El {
    let name = file_name(path).to_owned();
    let target = path.to_owned();
    let mut header = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .px(12.0)
        .py(7.0)
        .fill(theme.bg_elevated)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(icon(&PDF, 15.0).color(theme.badge_ink))
        .child(
            row().grow(1.0).min_w(0.0).child(
                text(name)
                    .font(theme.ui(500.0))
                    .color(theme.text_normal)
                    .truncate(),
            ),
        )
        .child(
            row()
                .items_center()
                .gap(2.0)
                .px(3.0)
                .py(1.0)
                .radius(5.0)
                .fill(if theme.dark {
                    theme.code_bg.alpha(0.55)
                } else {
                    theme.track
                })
                .border(1.0, theme.border)
                .child(step_button(
                    theme,
                    format!("{key}:prev"),
                    t(Msg::PdfPreviousPage),
                    &PREV,
                    page > 1,
                    {
                        let key = key.to_owned();
                        move |state: &mut State, _: &mut Tx| {
                            state
                                .pdf
                                .set_inline_page(&key, page.saturating_sub(1).max(1));
                        }
                    },
                ))
                .child(
                    el().key(format!("{key}:page-count"))
                        .role("status")
                        .label(counter(page, pages))
                        .px(4.0)
                        .center()
                        .child(
                            text(counter(page, pages))
                                .font(theme.ui_small(500.0))
                                .color(theme.text_normal)
                                .nowrap(),
                        ),
                )
                .child(step_button(
                    theme,
                    format!("{key}:next"),
                    t(Msg::PdfNextPage),
                    &NEXT,
                    pages > 0 && page < pages,
                    {
                        let key = key.to_owned();
                        move |state: &mut State, _: &mut Tx| {
                            state.pdf.set_inline_page(&key, page + 1);
                        }
                    },
                )),
        );
    if theme.dark {
        let adapt_key = key.to_owned();
        header = header.child(adapt_button(
            theme,
            format!("{key}:adapt"),
            adapted,
            move |state: &mut State, _: &mut Tx| state.pdf.toggle_inline_adapt(&adapt_key),
        ));
    }
    if pages > 0 {
        let open = target.clone();
        header = header.child(
            widgets::ghost_button(theme, format!("{key}:open-tab"), t(Msg::PdfOpenInTab))
                .label(t(Msg::PdfOpenInTab))
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.open_pdf(pane, &open, Some(page), tx, true);
                }),
        );
    }
    let external = target;
    header.child(
        widgets::ghost_button(theme, format!("{key}:external"), t(Msg::PdfOpenExternally))
            .label(t(Msg::PdfOpenExternally))
            .on_press_tx(move |state: &mut State, tx: &mut Tx| open_external(state, &external, tx)),
    )
}

/// The width a preview card draws its page at, honouring `![[paper.pdf|420]]`.
fn embed_width(theme: &Theme, size: Option<&str>) -> f32 {
    let cap = if theme.readable_line_length {
        theme.readable_width
    } else {
        theme::PDF_EMBED_WIDTH
    } - 2.0 * EMBED_GUTTER;
    size.and_then(|size| size.split('x').next()?.trim().parse::<f32>().ok())
        .filter(|wanted| *wanted >= 1.0)
        .unwrap_or(cap)
        .min(cap)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use super::*;
    use crate::{State, pane_key, view};

    fn poppler() -> bool {
        ["pdfinfo", "pdftoppm"].iter().all(|tool| {
            Command::new(tool)
                .arg("-v")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        })
    }

    fn vault(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("margen-pdf-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Assets")).unwrap();
        root.canonicalize().unwrap()
    }

    fn adopted(root: &Path) -> Viewer {
        let mut viewer = Viewer::with_sync(true);
        viewer.adopt(root);
        viewer
    }

    /// A valid multi-page PDF, one colored rectangle per page, so tests need no fixture file.
    fn sample_pdf(pages: usize) -> Vec<u8> {
        let mut objects: Vec<String> = Vec::new();
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 3 + i * 2)).collect();
        objects.push("<< /Type /Catalog /Pages 2 0 R >>".to_owned());
        objects.push(format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} >>",
            kids.join(" ")
        ));
        for index in 0..pages {
            let content = 5 + index * 2;
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 200] /Contents {content} 0 R /Resources << >> >>"
            ));
            let shade = (40 + index * 60).min(255);
            let stream = format!("0.2 0.3 0.4 rg 0 0 320 200 re f 1 1 1 rg {shade} 20 40 40 re f");
            objects.push(format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            ));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn runtime(state: State) -> Runtime<State> {
        let mut rt = Runtime::new(state, view, (1100.0, 860.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt.frame(0.0);
        rt
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    fn texts(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect()
    }

    fn rect(rt: &Runtime<State>, key: &str) -> Option<[f32; 4]> {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .map(|element| element.rect)
    }

    #[test]
    fn reads_the_page_count_size_and_rotation_from_pdfinfo() {
        let report = "\
Custom Metadata: no
Pages:           12
Encrypted:       no
Page size:       612 x 792 pts (letter)
Page rot:        90
File size:       1234 bytes
PDF version:     1.7
";
        let meta = parse_info(report).expect("a report parses");
        assert_eq!(meta.pages, 12);
        assert_eq!(meta.size, [612.0, 792.0]);
        assert_eq!(meta.rotation, 90);
        assert_eq!(meta.display_size(), [792.0, 612.0], "a quarter turn swaps");
        assert!(parse_info("Pages:           1\n").is_none(), "no page size");
        assert!(parse_info("Page size: 10 x 10 pts\n").is_none(), "no count");
        assert!(parse_info("").is_none());
        assert_eq!(
            parse_info("Pages: 2\nPage size: 320 x 200 pts\nPage rot: 270"),
            Some(Meta {
                pages: 2,
                size: [320.0, 200.0],
                rotation: 270
            })
        );
    }

    #[test]
    fn reads_the_page_fragment_of_an_embed() {
        assert_eq!(page_of(Some("page=3")), Some(3));
        assert_eq!(page_of(Some("Page = 12")), Some(12));
        assert_eq!(page_of(Some("page=0")), None);
        assert_eq!(page_of(Some("page=x")), None);
        assert_eq!(page_of(Some("intro")), None);
        assert_eq!(page_of(Some("")), None);
        assert_eq!(page_of(None), None);
    }

    #[test]
    fn quantizes_the_resolution_to_steps_the_cache_reuses() {
        assert_eq!(bucket(1.0, [612.0, 792.0]), 144, "100% on a retina display");
        assert_eq!(bucket(2.0, [612.0, 792.0]), 288);
        assert_eq!(bucket(0.1, [612.0, 792.0]), DPI_MIN);
        assert_eq!(
            bucket(50.0, [320.0, 200.0]),
            DPI_MAX,
            "a small page reaches the resolution cap"
        );
        assert!(
            bucket(50.0, [612.0, 792.0]) < DPI_MAX,
            "the pixel cap bounds a letter page first"
        );
        assert_eq!(
            bucket(1.0, [3000.0, 4000.0]),
            DPI_MIN,
            "a huge page rasters at the floor"
        );
        assert_eq!(bucket(1.0, [320.0, 200.0]) % DPI_STEP, 0);
    }

    #[test]
    fn the_cache_drops_the_least_recently_drawn_page_when_it_is_full() {
        let root = vault("lru");
        let viewer = adopted(&root);
        let key = |page: usize| PageKey {
            path: "Assets/paper.pdf".to_owned(),
            page,
            dpi: 144,
            adapted: false,
        };
        let rgba = vec![255u8; 8 * 8 * 4];
        for page in 1..=CACHE_PAGES + 1 {
            let image = viewer.images.rgba(8, 8, rgba.clone());
            image.wait().expect("the page decodes");
            viewer
                .store
                .lock()
                .unwrap()
                .insert_page(key(page), image, rgba.len());
        }
        let cached = |page: usize| viewer.store.lock().unwrap().pages.contains_key(&key(page));
        assert!(!cached(1), "the first page was the oldest");
        assert!(cached(CACHE_PAGES + 1));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_damaged_pdf_reports_an_unreadable_page_instead_of_a_stale_pending() {
        if !poppler() {
            return;
        }
        let root = vault("damaged");
        fs::write(root.join("Assets/broken.pdf"), b"%PDF-1.4\nnot really").unwrap();
        let viewer = adopted(&root);
        assert_eq!(
            viewer.meta("Assets/broken.pdf"),
            MetaView::Failed(Reason::Unreadable)
        );
        assert!(matches!(
            viewer.page("Assets/broken.pdf", 1, 144),
            PageView::Failed(Reason::Unreadable)
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_tool_falls_back_instead_of_hanging() {
        let root = vault("tools");
        fs::write(root.join("Assets/paper.pdf"), sample_pdf(1)).unwrap();
        let mut viewer = adopted(&root);
        viewer.tools = Tools {
            info: "margen-no-such-pdfinfo".to_owned(),
            render: "margen-no-such-pdftoppm".to_owned(),
        };
        assert_eq!(
            viewer.meta("Assets/paper.pdf"),
            MetaView::Failed(Reason::MissingTools)
        );
        assert!(matches!(
            viewer.page("Assets/paper.pdf", 1, 144),
            PageView::Failed(Reason::MissingTools)
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_pdf_swapped_for_a_link_out_of_the_vault_is_refused() {
        if !poppler() {
            return;
        }
        let root = vault("swap");
        let outside = vault("swap-outside");
        fs::write(outside.join("secret.pdf"), sample_pdf(1)).unwrap();
        let viewer = adopted(&root);
        fs::write(root.join("Assets/paper.pdf"), sample_pdf(1)).unwrap();
        assert!(matches!(
            viewer.meta("Assets/paper.pdf"),
            MetaView::Ready(_)
        ));
        fs::remove_file(root.join("Assets/paper.pdf")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.pdf"), root.join("Assets/paper.pdf"))
            .unwrap();
        let mut swapped = adopted(&root);
        assert_eq!(
            swapped.meta("Assets/paper.pdf"),
            MetaView::Failed(Reason::Refused)
        );
        assert!(matches!(
            swapped.page("Assets/paper.pdf", 1, 144),
            PageView::Failed(Reason::Refused)
        ));
        swapped.inline.clear();
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    fn within(inner: [f32; 4], outer: [f32; 4]) -> bool {
        inner[0] >= outer[0] - 0.5 && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
    }

    #[test]
    fn the_toolbar_and_a_fitted_page_stay_inside_a_small_or_split_pane() {
        if !poppler() {
            return;
        }
        let root = vault("narrow");
        // A long name: its untruncated title must not set the toolbar's width.
        let name =
            "Assets/a-long-reference-paper-about-colour-theory-fundamentals-and-contrast.pdf";
        fs::write(root.join(name), sample_pdf(2)).unwrap();
        fs::write(root.join("Other.md"), "# Other\n").unwrap();
        let mut state = State::open(vec![root.clone()], true);
        state.open_sync(name).expect("the pdf opens");
        let mut rt = runtime(state);
        let controls = [
            "pdf-prev",
            "pdf-page-count",
            "pdf-next",
            "pdf-zoom-out",
            "pdf-zoom",
            "pdf-zoom-in",
            "pdf-external",
        ];
        let check = |rt: &Runtime<State>, case: &str| {
            let pane = rect(rt, "pane:0").expect("the pane draws");
            let bar = rect(rt, &pane_key(0, "pdf-toolbar")).expect("the toolbar draws");
            assert!(
                within(bar, pane),
                "{case}: toolbar {bar:?} leaves pane {pane:?}"
            );
            for control in controls {
                let at = rect(rt, &pane_key(0, control)).expect("every control draws");
                assert!(within(at, pane), "{case}: {control} {at:?} leaves {pane:?}");
            }
            let page = rect(rt, &pane_key(0, "pdf-page")).expect("the page draws");
            assert!(
                within(page, pane),
                "{case}: fitted page {page:?} leaves {pane:?}"
            );
        };
        rt.set_viewport((900.0, 600.0), 1.0);
        for _ in 0..4 {
            rt.frame(0.0);
        }
        check(&rt, "900x600");
        rt.state
            .split_with_note("Other.md")
            .expect("the split opens");
        for _ in 0..4 {
            rt.frame(0.0);
        }
        check(&rt, "900x600 split");

        // Zoomed past the pane, the page keeps its zoom and its left edge stays reachable.
        rt.update(|state, _| state.pdf_set_zoom(0, Zoom::Percent(300)));
        for _ in 0..4 {
            rt.frame(0.0);
        }
        let pane = rect(&rt, "pane:0").expect("the pane draws");
        let page = rect(&rt, &pane_key(0, "pdf-page")).expect("the page draws");
        assert!(page[2] > pane[2], "300% draws wider than the pane");
        assert!(page[0] >= pane[0], "the zoomed page starts inside the pane");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pdf_tab_turns_pages_zooms_and_opens_externally() {
        if !poppler() {
            return;
        }
        let root = vault("tab");
        fs::write(root.join("Assets/pages.pdf"), sample_pdf(3)).unwrap();
        let mut state = State::open(vec![root.clone()], true);
        state.open_sync("Assets/pages.pdf").expect("the pdf opens");
        let mut rt = runtime(state);
        assert_eq!(rt.state.pdf_doc(0).expect("a viewer tab").page, 1);
        assert_eq!(rt.state.panes[0].active_tab().title(), "pages.pdf");
        assert!(texts(&rt).iter().any(|text| text == "1 / 3"));
        let page = rect(&rt, &pane_key(0, "pdf-page")).expect("the page draws");
        assert!(page[3] > 100.0, "the page has the raster's height");
        click(&mut rt, &pane_key(0, "pdf-next"));
        assert_eq!(rt.state.pdf_doc(0).expect("a viewer tab").page, 2);
        assert!(texts(&rt).iter().any(|text| text == "2 / 3"));
        rt.key(KeyEvent {
            key: Key::Right,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.pdf_doc(0).expect("a viewer tab").page, 3);
        click(&mut rt, &pane_key(0, "pdf-next"));
        assert_eq!(
            rt.state.pdf_doc(0).expect("a viewer tab").page,
            3,
            "the last page is the end"
        );
        assert!(texts(&rt).iter().any(|text| text == "3 / 3"));
        click(&mut rt, &pane_key(0, "pdf-page"));
        rt.key(KeyEvent {
            key: Key::Left,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(
            rt.state.pdf_doc(0).expect("a viewer tab").page,
            2,
            "a press on the page keeps the arrow keys working"
        );
        click(&mut rt, &pane_key(0, "pdf-zoom-out"));
        assert_eq!(
            rt.state.pdf_doc(0).expect("a viewer tab").zoom,
            Zoom::Percent(75)
        );
        let narrow = rect(&rt, &pane_key(0, "pdf-page")).expect("the page draws");
        click(&mut rt, &pane_key(0, "pdf-zoom-in"));
        assert_eq!(
            rt.state.pdf_doc(0).expect("a viewer tab").zoom,
            Zoom::Percent(100)
        );
        let zoomed = rect(&rt, &pane_key(0, "pdf-page")).expect("the page draws");
        assert!(zoomed[2] > narrow[2], "zooming draws the page wider");
        click(&mut rt, &pane_key(0, "pdf-zoom"));
        assert_eq!(rt.state.pdf_doc(0).expect("a viewer tab").zoom, Zoom::Fit);
        click(&mut rt, &pane_key(0, "pdf-external"));
        let requests = rt.take_path_requests();
        assert_eq!(
            requests.first().map(|request| request.path.clone()),
            Some(root.join("Assets/pages.pdf"))
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pdf_embed_draws_a_page_and_opens_in_a_tab() {
        if !poppler() {
            return;
        }
        let mut state = State::open(vec![crate::fixture::root()], true);
        let source = "![[REF_color-theory-fundamentals.pdf|420]]\n";
        state.panes[0].tabs[0].note = Some(crate::vault::LoadedNote {
            path: "Demo.md".to_owned(),
            source: source.to_owned(),
            document: core_markdown::parse(source),
        });
        state.panes[0].tabs[0].editor.mode = crate::editor_view::Mode::Reading;
        let mut rt = runtime(state);
        let key = pane_key(0, "embed-REF_color-theory-fundamentals.pdf");
        let page = rect(&rt, &format!("{key}:page")).expect("the preview draws the page");
        assert!(page[2] > 100.0 && page[3] > 60.0, "the page keeps its size");
        assert!(texts(&rt).iter().any(|text| text == "1 / 1"));
        click(&mut rt, &format!("{key}:open-tab"));
        let doc = rt.state.pdf_doc(0).expect("a viewer tab opened");
        assert_eq!(doc.path, "REF_color-theory-fundamentals.pdf");
        assert_eq!(rt.state.panes[0].tabs.len(), 2, "the note stays open");
    }

    #[test]
    fn a_missing_pdf_keeps_its_card_and_its_name() {
        let root = vault("missing");
        fs::write(root.join("Assets/paper.pdf"), b"%PDF-1.4\nnot really").unwrap();
        let mut state = State::open(vec![root.clone()], true);
        let source = "![[paper.pdf]]\n";
        state.panes[0].tabs[0].note = Some(crate::vault::LoadedNote {
            path: "Demo.md".to_owned(),
            source: source.to_owned(),
            document: core_markdown::parse(source),
        });
        state.panes[0].tabs[0].editor.mode = crate::editor_view::Mode::Reading;
        let rt = runtime(state);
        assert!(texts(&rt).iter().any(|text| text == "paper.pdf"));
        assert!(
            rect(&rt, &pane_key(0, "embed-paper.pdf")).is_some(),
            "a broken pdf keeps its card"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A frame loop for the paths that run on task threads: `sync` is off, so the vault, the
    /// metadata and the page all arrive through wakers.
    fn wait_for_drawn_page(rt: &mut Runtime<State>) -> Option<[f32; 4]> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            // The handle lays out at the raster's size only once the cache decoded it.
            if let Some(page) = rect(rt, &pane_key(0, "pdf-page")).filter(|page| page[3] > 100.0) {
                return Some(page);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            rt.frame(0.0);
        }
        None
    }

    #[test]
    fn the_viewer_rasterizes_on_a_worker_when_not_headless() {
        if !poppler() {
            return;
        }
        let root = vault("async");
        fs::write(root.join("Assets/pages.pdf"), sample_pdf(2)).unwrap();
        let state = State::open_with(vec![root.clone()], false, false);
        let mut rt = Runtime::new(state, view, (1000.0, 800.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while rt.state.tree.children().is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "the vault loads on the worker"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            rt.frame(0.0);
        }
        rt.update(|state, _| {
            state.open_sync("Assets/pages.pdf").expect("the pdf opens");
        });
        rt.frame(0.0);
        wait_for_drawn_page(&mut rt).expect("the worker produced and decoded the page");
        assert!(texts(&rt).iter().any(|text| text == "1 / 2"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn leaving_a_pdf_tab_shows_the_note_and_back_returns_to_its_page() {
        if !poppler() {
            return;
        }
        let root = vault("history");
        fs::write(root.join("Assets/pages.pdf"), sample_pdf(3)).unwrap();
        fs::write(root.join("Note.md"), "# A note\n").unwrap();
        let mut state = State::open(vec![root.clone()], true);
        state.open_sync("Assets/pages.pdf").expect("the pdf opens");
        let mut tx = rune::Tx::default();
        state.pdf_step(0, 1, &mut tx);
        assert_eq!(
            state.pdf_doc(0).expect("the viewer").page,
            2,
            "two pages in"
        );
        state.open_path("Note.md", false, &mut tx);
        assert!(state.pdf_doc(0).is_none(), "the note replaced the pdf");
        assert_eq!(state.active_path(), Some("Note.md"));
        state.go_back(0, &mut tx);
        assert_eq!(
            state.pdf_doc(0).expect("back returns to the pdf").page,
            2,
            "back returns to the page the reader left"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_wikilink_to_a_pdf_opens_the_viewer_tab() {
        let root = vault("link");
        fs::create_dir_all(root.join("Notes")).unwrap();
        fs::write(root.join("Notes/Links.md"), "[[paper.pdf]]\n").unwrap();
        fs::write(root.join("Assets/paper.pdf"), sample_pdf(2)).unwrap();
        let mut state = State::open(vec![root.clone()], true);
        state.open_sync("Notes/Links.md").expect("the note opens");
        assert_eq!(
            state.resolve_link("Notes/Links.md", "paper.pdf").as_deref(),
            Some("Assets/paper.pdf"),
            "a link finds the pdf in the attachment folder"
        );
        let mut tx = rune::Tx::default();
        state.activate_wikilink(0, "paper.pdf", None, &mut tx);
        assert_eq!(
            state.pdf_doc(0).expect("the viewer tab opens").path,
            "Assets/paper.pdf"
        );
        assert_eq!(
            state.panes[0].tabs.len(),
            2 - 1,
            "the link replaced the note"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn dark_theme_adaptation_maps_white_paper_to_dark_gruvbox_and_keeps_hue() {
        let ppm = b"P6\n# test\n3 1\n255\n\xff\xff\xff\x00\x00\x00\xe0\x30\x30";
        let (w, h, rgb) = parse_ppm(ppm).expect("valid P6 ppm");
        assert_eq!((w, h), (3, 1));
        let rgba = adapt_gruvbox_dark(rgb);
        assert_eq!(rgba.len(), 12);
        // White paper -> dark Gruvbox paper (~#242525)
        assert!(rgba[0] < 50 && rgba[1] < 50 && rgba[2] < 50);
        // Black text -> warm parchment ink (~#d4be98)
        assert!(rgba[4] > 190 && rgba[5] > 170 && rgba[6] > 130);
        // Red accent keeps red dominant over blue
        assert!(rgba[8] > rgba[10] + 60);
    }
}
