//! Device-local shell state: where the panel sizes live and how they are written.
//!
//! The file is `device.toml` in the platform's configuration folder. Reading happens once at
//! startup, on the background loader. Writing goes through one worker thread that coalesces
//! changes, so a drag never touches the disk on the UI thread and a burst of moves becomes one
//! write 500 ms after the drag ends. Only the keys the shell owns change: comments, other
//! settings and unknown keys stay as the user wrote them.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use core_config::{DeviceSettings, edit};

use crate::theme;

/// How long a quiet period has to last before the sizes are written.
const DEBOUNCE: Duration = Duration::from_millis(500);

/// The sizes the shell keeps per device, outliving a launch but never syncing.
#[derive(Clone, Debug, PartialEq)]
pub struct Panels {
    pub sidebar_width: f32,
    pub sidebar_collapsed: bool,
    pub right_sidebar_width: f32,
    pub right_sidebar_collapsed: bool,
    pub split_ratio: f32,
    /// The window size in points, once a layout has reported it.
    pub window: Option<(f32, f32)>,
    /// Recently opened vault paths when modified by the app. `None` keeps the file's entry intact.
    pub recent_vaults: Option<Vec<String>>,
    /// The interface zoom, 1 at the default size.
    pub ui_zoom: f32,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            sidebar_width: theme::SIDEBAR_WIDTH,
            sidebar_collapsed: false,
            right_sidebar_width: theme::RIGHT_SIDEBAR_WIDTH,
            right_sidebar_collapsed: true,
            split_ratio: 0.5,
            window: None,
            recent_vaults: None,
            ui_zoom: 1.0,
        }
    }
}

/// The device settings file's path: `$XDG_CONFIG_HOME/margen/device.toml` on Linux, the
/// Application Support folder on macOS and `%APPDATA%` on Windows.
pub fn default_path() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    }?;
    Some(base.join("margen").join("device.toml"))
}

/// Reads the device settings; a missing or unreadable file is the defaults.
pub fn read(path: &Path) -> DeviceSettings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| DeviceSettings::parse(&text).ok())
        .map(|loaded| loaded.value)
        .unwrap_or_default()
}

/// The smallest and largest window edge restored from the file, in logical pixels. The upper
/// bound keeps a hand-edited value from reaching the windowing backend, which cannot take it.
const WINDOW_MIN: f32 = 900.0;
const WINDOW_MAX: f32 = 16384.0;
const WINDOW_MIN_HEIGHT: f32 = 600.0;

/// The window size from the last run, bounded to a range the window can open at.
pub fn window_size(path: &Path) -> Option<(f32, f32)> {
    let settings = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| DeviceSettings::parse(&text).ok())?
        .value;
    let (width, height) = (settings.window.width, settings.window.height);
    (width.is_finite() && height.is_finite()).then(|| {
        (
            width.clamp(WINDOW_MIN, WINDOW_MAX),
            height.clamp(WINDOW_MIN_HEIGHT, WINDOW_MAX),
        )
    })
}

/// A name no other instance or earlier call uses: process id, nanoseconds and a counter.
fn unique_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        "{}.{nanos}.{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Writes `bytes` to a new file beside `path` that nothing else can have opened, and flushes it.
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let result = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("{}: {error}", path.display()));
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// Writes the panel sizes, keeping every other key, comment and line ending in the file.
///
/// The file is read here, right before the edit, so keys another instance added since the last
/// write survive. A file that does not parse (or is not UTF-8) is copied to a unique
/// `device.toml.bad.*` first, and nothing is written when that copy fails.
pub fn write(path: &Path, panels: Panels) -> Result<(), String> {
    let existing = match std::fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let mut text = String::new();
    if let Some(bytes) = existing {
        match String::from_utf8(bytes) {
            Ok(read) if DeviceSettings::parse(&read).is_ok() => text = read,
            Ok(read) => backup(path, read.as_bytes())?,
            Err(error) => backup(path, error.as_bytes())?,
        }
    }
    if text.trim().is_empty() {
        text = DeviceSettings::default()
            .to_toml()
            .map_err(|error| error.to_string())?;
    }
    text = edit::set(
        &text,
        &["left_sidebar", "width"],
        f64::from(panels.sidebar_width),
    )
    .map_err(|error| error.to_string())?;
    text = edit::set(
        &text,
        &["left_sidebar", "collapsed"],
        panels.sidebar_collapsed,
    )
    .map_err(|error| error.to_string())?;
    text = edit::set(
        &text,
        &["right_sidebar", "width"],
        f64::from(panels.right_sidebar_width),
    )
    .map_err(|error| error.to_string())?;
    text = edit::set(
        &text,
        &["right_sidebar", "collapsed"],
        panels.right_sidebar_collapsed,
    )
    .map_err(|error| error.to_string())?;
    text = edit::set(&text, &["split_ratio"], f64::from(panels.split_ratio))
        .map_err(|error| error.to_string())?;
    // Two decimals, so a 110% zoom reads `1.1` rather than its `f32` expansion.
    let zoom = (f64::from(panels.ui_zoom) * 100.0).round() / 100.0;
    text = edit::set(&text, &["ui_zoom"], zoom).map_err(|error| error.to_string())?;

    if let Some((width, height)) = panels.window {
        text = edit::set(&text, &["window", "width"], f64::from(width))
            .map_err(|error| error.to_string())?;
        text = edit::set(&text, &["window", "height"], f64::from(height))
            .map_err(|error| error.to_string())?;
    }
    if let Some(recent) = panels
        .recent_vaults
        .as_ref()
        .filter(|list| !list.is_empty())
    {
        text = edit::set(&text, &["recent_vaults"], recent.clone())
            .map_err(|error| error.to_string())?;
    }

    // A private temporary file in the same directory, flushed and renamed, so no reader or other
    // instance ever sees a partial file.
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp.{}", unique_suffix()));
    let temporary = path.with_file_name(name);
    write_new(&temporary, text.as_bytes())?;
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        format!("{}: {error}", path.display())
    })
}

/// Keeps an unreadable device file under a name that cannot replace an earlier backup.
fn backup(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".bad.{}", unique_suffix()));
    write_new(&path.with_file_name(name), bytes)
}

enum Message {
    Save(Panels),
    /// Write now and report back, for quit.
    Flush(Panels, Sender<()>),
}

/// The worker that writes panel sizes once the drags stop.
pub struct Saver {
    sender: Sender<Message>,
}

impl Saver {
    pub fn new(path: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel::<Message>();
        thread::Builder::new()
            .name("margen-device".to_owned())
            .spawn(move || {
                while let Ok(first) = receiver.recv() {
                    let mut next = Some(first);
                    let (panels, done) = loop {
                        match next.take() {
                            Some(Message::Save(panels)) => match receiver.recv_timeout(DEBOUNCE) {
                                Ok(message) => next = Some(message),
                                Err(RecvTimeoutError::Timeout) => break (panels, None),
                                Err(RecvTimeoutError::Disconnected) => {
                                    let _ = write(&path, panels);
                                    return;
                                }
                            },
                            Some(Message::Flush(panels, done)) => break (panels, Some(done)),
                            None => unreachable!("the loop always sets the next message"),
                        }
                    };
                    let _ = write(&path, panels);
                    if let Some(done) = done {
                        let _ = done.send(());
                    }
                }
            })
            .ok();
        Self { sender }
    }

    /// Queues a write; only the last sizes before the quiet period reach the disk.
    pub fn save(&self, panels: Panels) {
        let _ = self.sender.send(Message::Save(panels));
    }

    /// Writes the sizes now and waits for the disk, so quit does not lose the last 500 ms.
    pub fn flush(&self, panels: Panels) {
        let (done, wait) = mpsc::channel();
        if self.sender.send(Message::Flush(panels, done)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!("margen-{name}-{}-{stamp}", std::process::id()))
    }

    #[test]
    fn writing_keeps_the_rest_of_the_file() {
        let dir = scratch("device-write");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("device.toml");
        std::fs::write(
            &path,
            "# mine\nrecent_vaults = [\"/notes\"]\n\n[left_sidebar]\nwidth = 300.0 # kept\n",
        )
        .expect("device file");

        let panels = Panels {
            sidebar_width: 320.0,
            sidebar_collapsed: true,
            right_sidebar_width: 310.0,
            right_sidebar_collapsed: false,
            split_ratio: 0.4,
            window: Some((1400.0, 900.0)),
            recent_vaults: None,
            ui_zoom: 1.1,
        };
        write(&path, panels).expect("write");

        let text = std::fs::read_to_string(&path).expect("read back");
        assert!(text.contains("# mine"), "{text}");
        assert!(text.contains("width = 320.0 # kept"), "{text}");
        let loaded = DeviceSettings::parse(&text).expect("parses");
        assert_eq!(loaded.value.right_sidebar.width, 310.0);
        assert!(!loaded.value.right_sidebar.collapsed);
        assert_eq!(loaded.value.left_sidebar.width, 320.0);
        assert!(loaded.value.left_sidebar.collapsed);
        assert_eq!(loaded.value.split_ratio, 0.4);
        assert_eq!(loaded.value.recent_vaults, ["/notes"]);
        assert!(text.contains("ui_zoom = 1.1"), "{text}");
        assert_eq!(loaded.value.ui_zoom, 1.1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_saver_writes_the_last_sizes_after_the_drag_stops() {
        let dir = scratch("device-save");
        let path = dir.join("device.toml");
        let saver = Saver::new(path.clone());
        saver.save(Panels {
            sidebar_width: 260.0,
            ..Panels::default()
        });
        saver.save(Panels {
            sidebar_width: 344.0,
            ..Panels::default()
        });

        let mut text = String::new();
        for _ in 0..60 {
            if let Ok(read) = std::fs::read_to_string(&path) {
                text = read;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            text.contains("width = 344.0"),
            "the last size reached the disk: {text:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
