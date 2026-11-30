//! Device-local shell state: where the panel sizes live and how they are written.
//!
//! The file is `device.toml` in the platform's configuration folder. Reading happens once at
//! startup, on the background loader. Writing goes through one worker thread that coalesces
//! changes, so a drag never touches the disk on the UI thread and a burst of moves becomes one
//! write 500 ms after the drag ends. Only the keys the shell owns change: comments, other
//! settings and unknown keys stay as the user wrote them.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use core_config::{DeviceSettings, edit};

use crate::theme;

/// How long a quiet period has to last before the sizes are written.
const DEBOUNCE: Duration = Duration::from_millis(500);

/// The sizes the shell keeps per device, outliving a launch but never syncing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panels {
    pub sidebar_width: f32,
    pub sidebar_collapsed: bool,
    pub split_ratio: f32,
    /// The window size in points, once a layout has reported it.
    pub window: Option<(f32, f32)>,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            sidebar_width: theme::SIDEBAR_WIDTH,
            sidebar_collapsed: false,
            split_ratio: 0.5,
            window: None,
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

/// The window size from the last run, bounded below by the window's minimum size.
pub fn window_size(path: &Path) -> Option<(f32, f32)> {
    let settings = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| DeviceSettings::parse(&text).ok())?
        .value;
    let (width, height) = (settings.window.width, settings.window.height);
    (width.is_finite() && height.is_finite()).then(|| (width.max(900.0), height.max(600.0)))
}

/// Writes the panel sizes, keeping every other key, comment and line ending in the file.
pub fn write(path: &Path, panels: Panels) -> Result<(), String> {
    let mut text = std::fs::read_to_string(path).unwrap_or_default();
    if DeviceSettings::parse(&text).is_err() {
        // A file that does not parse is kept beside the new one instead of being overwritten.
        let _ = std::fs::rename(path, path.with_extension("toml.bad"));
        text.clear();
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
    text = edit::set(&text, &["split_ratio"], f64::from(panels.split_ratio))
        .map_err(|error| error.to_string())?;

    if let Some((width, height)) = panels.window {
        text = edit::set(&text, &["window", "width"], f64::from(width))
            .map_err(|error| error.to_string())?;
        text = edit::set(&text, &["window", "height"], f64::from(height))
            .map_err(|error| error.to_string())?;
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    // A temporary file and a rename keep a partial write from replacing a readable one.
    let temporary = path.with_extension("toml.tmp");
    std::fs::write(&temporary, text)
        .map_err(|error| format!("{}: {error}", temporary.display()))?;
    std::fs::rename(&temporary, path).map_err(|error| format!("{}: {error}", path.display()))
}

/// The worker that writes panel sizes once the drags stop.
pub struct Saver {
    sender: Sender<Panels>,
}

impl Saver {
    pub fn new(path: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel::<Panels>();
        thread::Builder::new()
            .name("margen-device".to_owned())
            .spawn(move || {
                while let Ok(mut panels) = receiver.recv() {
                    loop {
                        match receiver.recv_timeout(DEBOUNCE) {
                            Ok(next) => panels = next,
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => {
                                let _ = write(&path, panels);
                                return;
                            }
                        }
                    }
                    let _ = write(&path, panels);
                }
            })
            .ok();
        Self { sender }
    }

    /// Queues a write; only the last sizes before the quiet period reach the disk.
    pub fn save(&self, panels: Panels) {
        let _ = self.sender.send(panels);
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
            split_ratio: 0.4,
            window: Some((1400.0, 900.0)),
        };
        write(&path, panels).expect("write");

        let text = std::fs::read_to_string(&path).expect("read back");
        assert!(text.contains("# mine"), "{text}");
        assert!(text.contains("width = 320.0 # kept"), "{text}");
        let loaded = DeviceSettings::parse(&text).expect("parses");
        assert_eq!(loaded.value.left_sidebar.width, 320.0);
        assert!(loaded.value.left_sidebar.collapsed);
        assert_eq!(loaded.value.split_ratio, 0.4);
        assert_eq!(loaded.value.recent_vaults, ["/notes"]);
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
