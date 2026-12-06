//! Interface zoom: the whole window larger or smaller, as a browser's page zoom.
//!
//! The zoom goes to Rune as [`rune::Cx::zoom`], which lays the view out in a window `1 / k` as
//! many points across and draws it at `k` times the window's scale. Every surface (ribbon,
//! explorer, tabs, editor, reading view, status bar, right panel, palettes, settings, dialogs,
//! PDF toolbar, Mermaid cards) scales together, and hit-testing, scrolling, popovers and the IME
//! area stay exact because Rune converts pointer input into the zoomed view's points.
//!
//! `Mod` + wheel, `Mod+=` / `Mod+-` / `Mod+0` and three palette commands step it by 10% between
//! 70% and 200%. The factor lives in the device file, so each machine keeps its own size and it
//! never syncs. Headless runs never read that file and stay at 100%.

use core_config::{UI_ZOOM_MAX, UI_ZOOM_MIN, commands as ids};
use rune::{El, Key, KeyEvent, MagnifyEvent, Tx, WheelEvent, row, text};

use crate::State;
use crate::commands::Command;
use crate::theme::Theme;

/// The zoom a new device starts at, and what reset returns to.
pub const DEFAULT: f32 = 1.0;
/// One zoom step: 10% of the default size.
pub const STEP: f32 = 0.1;
/// How long the percentage stays on screen after the last change, in seconds.
const INDICATOR_SECONDS: f64 = 1.2;
/// The magnification a `Mod` + wheel has to add up to before it takes one step. One mouse notch
/// (Rune reports +20% / -17%) is one step; a trackpad's small deltas add up to the same.
const WHEEL_THRESHOLD: f32 = 0.1;
/// Points of pixel-precise wheel per unit of magnification, as Rune converts a Ctrl + wheel.
const PRECISE_WHEEL: f32 = 200.0;
/// A wheel pause longer than this, in seconds, starts a fresh gesture.
const WHEEL_IDLE: f64 = 0.4;

/// The window's zoom and the wheel gesture working toward the next step.
#[derive(Clone, Debug)]
pub struct Zoom {
    factor: f32,
    /// Magnification added up by the current wheel gesture and not yet turned into a step.
    pending: f32,
    /// When the last wheel delta arrived, on the poll clock.
    last_wheel: f64,
    /// When the percentage hides; `None` while it is hidden.
    shown_until: Option<f64>,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            factor: DEFAULT,
            pending: 0.0,
            last_wheel: f64::NEG_INFINITY,
            shown_until: None,
        }
    }
}

impl Zoom {
    /// The zoom factor, 1 at the default size.
    pub fn factor(&self) -> f32 {
        self.factor
    }

    /// Whether the percentage is on screen.
    pub fn indicator_shown(&self) -> bool {
        self.shown_until.is_some()
    }
}

/// `k` snapped to a whole step and kept in the supported range; anything not finite is the
/// default.
pub fn clamp(k: f32) -> f32 {
    if !k.is_finite() {
        return DEFAULT;
    }
    let snapped = (k / STEP).round() * STEP;
    // Round away the float noise of `n * 0.1` so 1.1 reads and writes as 1.1.
    ((snapped * 100.0).round() / 100.0).clamp(UI_ZOOM_MIN, UI_ZOOM_MAX)
}

/// The zoom as the indicator writes it: `110%`.
pub fn percent(k: f32) -> String {
    format!("{}%", (k * 100.0).round() as i32)
}

impl State {
    /// The interface zoom, 1 at the default size.
    pub fn ui_zoom(&self) -> f32 {
        self.zoom.factor
    }

    /// Sets the zoom from the device file: no indicator and no write back.
    pub(crate) fn restore_ui_zoom(&mut self, k: f32) {
        self.zoom.factor = clamp(k);
    }

    /// Sets the zoom, shows the percentage and queues the device write. Returns whether the
    /// zoom changed; at either end of the range the indicator still flashes so the press is
    /// acknowledged.
    pub fn set_ui_zoom(&mut self, k: f32, tx: &mut Tx) -> bool {
        let k = clamp(k);
        let changed = (k - self.zoom.factor).abs() > f32::EPSILON;
        self.zoom.factor = k;
        let until = tx.clock() + INDICATOR_SECONDS;
        self.zoom.shown_until = Some(until);
        tx.wake_at(until);
        if changed {
            self.panels_changed();
        }
        changed
    }

    /// Moves the zoom `steps` steps, positive larger.
    pub fn zoom_by(&mut self, steps: i32, tx: &mut Tx) -> bool {
        self.set_ui_zoom(self.zoom.factor + steps as f32 * STEP, tx)
    }

    /// Returns the interface to its default size.
    pub fn reset_zoom(&mut self, tx: &mut Tx) -> bool {
        self.set_ui_zoom(DEFAULT, tx)
    }

    /// Adds a `Mod` + wheel magnification (positive larger) to the gesture, taking one step each
    /// time it adds up to [`WHEEL_THRESHOLD`]. A pause or a change of direction starts over, so
    /// a stray delta never steps the zoom on its own.
    fn zoom_wheel(&mut self, delta: f32, tx: &mut Tx) {
        if delta == 0.0 || !delta.is_finite() {
            return;
        }
        let now = tx.clock();
        if now - self.zoom.last_wheel > WHEEL_IDLE || self.zoom.pending.signum() != delta.signum() {
            self.zoom.pending = 0.0;
        }
        self.zoom.last_wheel = now;
        self.zoom.pending += delta;
        if self.zoom.pending.abs() >= WHEEL_THRESHOLD - 1e-4 {
            let steps = if self.zoom.pending > 0.0 { 1 } else { -1 };
            self.zoom.pending = 0.0;
            self.zoom_by(steps, tx);
        }
    }
}

/// Hides the percentage once its time is up.
pub fn poll(state: &mut State, now: f64) -> bool {
    match state.zoom.shown_until {
        Some(until) if now >= until => {
            state.zoom.shown_until = None;
            true
        }
        _ => false,
    }
}

/// The palette commands. Their hotkeys come from `core-config`'s defaults.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(ids::ZOOM_IN, "Zoom in", |state, tx| {
            state.zoom_by(1, tx);
        })
        .repeatable(),
        Command::new(ids::ZOOM_OUT, "Zoom out", |state, tx| {
            state.zoom_by(-1, tx);
        })
        .repeatable(),
        Command::new(ids::RESET_ZOOM, "Reset zoom", |state, tx| {
            state.reset_zoom(tx);
        }),
    ]
}

/// The zoom keys no binding claimed: `Mod` with `+` (shifted `=` on most layouts, or the keypad
/// plus) zooms in, as every browser does, whatever the bound chord for zoom in is.
pub fn on_unbound_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !event.mods.cmd || event.mods.alt {
        return false;
    }
    let character = match &event.key {
        Key::Command(character) => *character,
        Key::Text(text) if text.chars().count() == 1 => text.chars().next().unwrap_or_default(),
        _ => return false,
    };
    match character {
        '+' => state.zoom_by(1, tx),
        '=' if event.mods.shift => state.zoom_by(1, tx),
        '_' => state.zoom_by(-1, tx),
        _ => return false,
    };
    true
}

/// The root's wheel handlers. A native Ctrl + wheel reaches `on_magnify` (the graph canvas,
/// whose own handler sits deeper, keeps it for its camera); a Cmd + wheel on macOS, or a
/// Ctrl + wheel a host leaves as a wheel, reaches `on_wheel`. Either way the delta is taken, so
/// the pane under the pointer does not scroll while the interface zooms. Trackpad pinches pass.
pub fn with_input(root: El) -> El {
    root.on_magnify(|state: &mut State, event: MagnifyEvent, tx: &mut Tx| {
        if !event.wheel {
            return false;
        }
        state.zoom_wheel(event.delta, tx);
        true
    })
    .on_wheel(|state: &mut State, event: WheelEvent, tx: &mut Tx| {
        if !(event.mods.cmd || event.mods.ctrl) || event.touch {
            return false;
        }
        // Content moving down (the wheel turned away from the user) zooms in, as in a browser.
        let delta = if event.precise {
            event.dy / PRECISE_WHEEL
        } else {
            event.dy.signum() * 0.2
        };
        state.zoom_wheel(delta, tx);
        true
    })
}

/// The percentage, briefly, at the window's top centre after the zoom changes.
pub fn indicator(theme: &Theme, state: &State) -> Option<El> {
    state.zoom.shown_until?;
    let label = percent(state.zoom.factor);
    Some(
        row()
            .key("zoom-indicator")
            .pin(Some(0.0), Some(INDICATOR_TOP), Some(0.0), None)
            .justify_center()
            .child(
                row()
                    .key("zoom-indicator-pill")
                    .role("status")
                    .label(format!(
                        "{} {label}",
                        crate::i18n::t(crate::i18n::Msg::ZoomLevel)
                    ))
                    .px(14.0)
                    .py(6.0)
                    .radius(8.0)
                    .fill(theme.bg_elevated)
                    .border(1.0, theme.modal_border)
                    .box_shadow(theme.menu_shadow())
                    .child(
                        text(label)
                            .font(theme.ui(600.0))
                            .color(theme.text_normal)
                            .a11y_hidden(),
                    ),
            ),
    )
}

/// The indicator's distance from the window's top: under the tab strip.
const INDICATOR_TOP: f32 = 56.0;

#[cfg(test)]
mod tests {
    use rune::{Env, Key, KeyEvent, MagnifyEvent, Mods, Runtime, WheelEvent};

    use super::*;
    use crate::{KITCHEN_SINK_NOTE, editor_view, on_key, pane_viewport, poll, view};

    fn shell(size: (f32, f32)) -> Runtime<State> {
        let mut state = State::open(vec![crate::fixture::root()], true);
        state
            .open_sync(KITCHEN_SINK_NOTE)
            .expect("the fixture note opens");
        for pane in &mut state.panes {
            for tab in &mut pane.tabs {
                tab.editor.mode = editor_view::Mode::Reading;
            }
        }
        let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
        rt.on_key = Some(on_key);
        rt.poll = Some(poll);
        for _ in 0..3 {
            rt.frame(0.0);
        }
        rt
    }

    fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is laid out"))
            .rect
    }

    fn primary(key: Key, shift: bool) -> KeyEvent {
        KeyEvent {
            key,
            mods: Mods {
                cmd: true,
                ctrl: true,
                shift,
                ..Mods::default()
            },
        }
    }

    fn key(rt: &mut Runtime<State>, event: KeyEvent) {
        rt.key(event);
        rt.frame(0.0);
    }

    fn ctrl_mods() -> Mods {
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        }
    }

    /// A point in the middle of the note, where a plain wheel scrolls the reading view.
    fn note_point(rt: &Runtime<State>) -> (f32, f32) {
        let pane = rect(rt, &pane_viewport(0));
        (pane[0] + pane[2] / 2.0, pane[1] + pane[3] / 2.0)
    }

    /// Where every keyed element inside the note viewport sits, to tell whether it scrolled.
    fn note_content(rt: &Runtime<State>) -> Vec<(String, [f32; 4])> {
        let pane = rect(rt, &pane_viewport(0));
        let mut content: Vec<(String, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter_map(|element| Some((element.key?, element.rect)))
            .filter(|(key, rect)| {
                key != &pane_viewport(0)
                    && rect[1] >= pane[1]
                    && rect[1] + rect[3] <= pane[1] + pane[3]
                    && rect[0] >= pane[0]
                    && rect[0] + rect[2] <= pane[0] + pane[2]
            })
            .collect();
        content.sort_by(|a, b| a.0.cmp(&b.0));
        content
    }

    #[test]
    fn clamp_snaps_to_steps_and_stays_in_range() {
        assert_eq!(clamp(1.0), 1.0);
        assert_eq!(clamp(1.04), 1.0);
        assert_eq!(clamp(1.06), 1.1);
        assert_eq!(clamp(0.1), 0.7);
        assert_eq!(clamp(9.0), 2.0);
        assert_eq!(clamp(f32::NAN), 1.0);
        assert_eq!(clamp(f32::INFINITY), 1.0);
        assert_eq!(percent(1.1), "110%");
        assert_eq!(percent(0.7), "70%");
    }

    #[test]
    fn headless_runs_start_at_the_default_zoom() {
        let rt = shell((1500.0, 844.0));
        assert_eq!(rt.state.ui_zoom(), 1.0);
        assert_eq!(rt.zoom(), 1.0, "Rune lays out unzoomed");
        assert!(!rt.state.zoom.indicator_shown());
    }

    #[test]
    fn ctrl_plus_minus_and_zero_step_and_reset_the_zoom() {
        let mut rt = shell((1500.0, 844.0));
        key(&mut rt, primary(Key::Command('='), false));
        assert_eq!(rt.state.ui_zoom(), 1.1, "Ctrl+= zooms in");
        assert_eq!(rt.zoom(), 1.1, "the view asks Rune for the zoom");
        key(&mut rt, primary(Key::Command('+'), true));
        assert_eq!(rt.state.ui_zoom(), 1.2, "Ctrl+Shift+= (a plus) zooms in");
        key(&mut rt, primary(Key::Command('+'), false));
        assert_eq!(
            rt.state.ui_zoom(),
            1.3,
            "Ctrl++ on a layout with a plus key zooms in"
        );
        key(&mut rt, primary(Key::Command('-'), false));
        assert_eq!(rt.state.ui_zoom(), 1.2, "Ctrl+- zooms out");
        key(&mut rt, primary(Key::Command('0'), false));
        assert_eq!(rt.state.ui_zoom(), 1.0, "Ctrl+0 resets");
        assert_eq!(rt.zoom(), 1.0);
    }

    #[test]
    fn the_zoom_stops_at_seventy_and_two_hundred_percent() {
        let mut rt = shell((1500.0, 844.0));
        for _ in 0..20 {
            key(&mut rt, primary(Key::Command('='), false));
        }
        assert_eq!(rt.state.ui_zoom(), 2.0);
        for _ in 0..30 {
            key(&mut rt, primary(Key::Command('-'), false));
        }
        assert_eq!(rt.state.ui_zoom(), 0.7);
    }

    #[test]
    fn the_palette_lists_the_zoom_commands_in_both_languages() {
        let rt = shell((1500.0, 844.0));
        for (id, english) in [
            (ids::ZOOM_IN, "Zoom in"),
            (ids::ZOOM_OUT, "Zoom out"),
            (ids::RESET_ZOOM, "Reset zoom"),
        ] {
            let command = rt
                .state
                .commands
                .iter()
                .find(|command| command.id == id)
                .unwrap_or_else(|| panic!("{id} is registered"));
            assert_eq!(command.name, english);
        }
        assert_eq!(
            crate::i18n::in_language(crate::i18n::Lang::Es, crate::i18n::Msg::ZoomIn),
            "Acercar"
        );
        assert_eq!(
            crate::i18n::in_language(crate::i18n::Lang::Es, crate::i18n::Msg::ResetZoom),
            "Restablecer el zoom"
        );
    }

    #[test]
    fn the_palette_command_zooms_and_shows_the_percentage_briefly() {
        let mut rt = shell((1500.0, 844.0));
        rt.update(|state, tx| crate::commands::run(state, ids::ZOOM_IN, tx));
        rt.frame(0.0);
        assert_eq!(rt.state.ui_zoom(), 1.1);
        assert!(rt.find("zoom-indicator-pill").is_some(), "110% shows");
        rt.frame(INDICATOR_SECONDS + 0.1);
        rt.frame(INDICATOR_SECONDS + 0.2);
        assert!(
            rt.find("zoom-indicator-pill").is_none(),
            "the percentage hides again"
        );
    }

    #[test]
    fn ctrl_wheel_steps_the_zoom_without_scrolling_the_note() {
        let mut rt = shell((1500.0, 844.0));
        let (x, y) = note_point(&rt);

        // A plain wheel scrolls the note, so the comparison below means something.
        let before = note_content(&rt);
        rt.wheel_event(WheelEvent::new(0.0, -240.0).at(x, y));
        for _ in 0..30 {
            rt.frame(0.0);
        }
        assert_ne!(note_content(&rt), before, "a plain wheel scrolls the note");
        assert_eq!(rt.state.ui_zoom(), 1.0, "a plain wheel does not zoom");

        // A native Ctrl + wheel notch arrives as a wheel magnify: +20% forward, -17% back.
        rt.magnify_event(MagnifyEvent::new(0.2).at(x, y).wheel(true));
        rt.frame(0.0);
        assert_eq!(rt.state.ui_zoom(), 1.1, "one forward notch is one step");
        rt.magnify_event(MagnifyEvent::new(1.0 / 1.2 - 1.0).at(x, y).wheel(true));
        rt.frame(0.0);
        assert_eq!(rt.state.ui_zoom(), 1.0, "one notch back is one step back");

        // Trackpad-sized deltas add up to a step instead of stepping on every event.
        for _ in 0..4 {
            rt.magnify_event(MagnifyEvent::new(0.02).at(x, y).wheel(true));
            rt.frame(0.0);
        }
        assert_eq!(
            rt.state.ui_zoom(),
            1.0,
            "small deltas wait for a whole step"
        );
        rt.magnify_event(MagnifyEvent::new(0.02).at(x, y).wheel(true));
        rt.frame(0.0);
        assert_eq!(rt.state.ui_zoom(), 1.1);

        // A trackpad pinch is not a wheel and leaves the interface alone.
        rt.magnify_event(MagnifyEvent::new(0.5).at(x, y));
        rt.frame(0.0);
        assert_eq!(rt.state.ui_zoom(), 1.1);

        // At the top of the range the layout cannot change, so any movement would be a scroll.
        rt.update(|state, tx| {
            state.set_ui_zoom(UI_ZOOM_MAX, tx);
        });
        for _ in 0..3 {
            rt.frame(0.0);
        }
        let (x, y) = note_point(&rt);
        let settled = note_content(&rt);
        rt.wheel_event(WheelEvent::new(0.0, 240.0).at(x, y).mods(ctrl_mods()));
        rt.magnify_event(MagnifyEvent::new(0.2).at(x, y).wheel(true));
        for _ in 0..30 {
            rt.frame(0.0);
        }
        assert_eq!(rt.state.ui_zoom(), UI_ZOOM_MAX);
        assert_eq!(note_content(&rt), settled, "Ctrl + wheel does not scroll");
    }

    #[test]
    fn cmd_wheel_zooms_where_the_host_leaves_it_a_wheel() {
        let mut rt = shell((1500.0, 844.0));
        let (x, y) = note_point(&rt);
        // macOS: Cmd + wheel is a plain wheel with the primary modifier.
        let cmd = Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        };
        rt.wheel_event(WheelEvent::new(0.0, 120.0).at(x, y).mods(cmd));
        rt.frame(0.0);
        assert_eq!(rt.state.ui_zoom(), 1.1, "wheel away from the user zooms in");
        rt.update(|state, _| state.zoom.last_wheel = f64::NEG_INFINITY);
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y).mods(cmd));
        rt.frame(0.0);
        assert_eq!(rt.state.ui_zoom(), 1.0, "wheel toward the user zooms out");
    }

    #[test]
    fn the_whole_interface_scales_not_only_the_note() {
        let size = (1500.0, 844.0);
        let mut rt = shell(size);
        let keys = [
            "shell",
            "sidebar",
            "ribbon",
            "status-bar",
            &pane_viewport(0),
        ];
        let before: Vec<[f32; 4]> = keys.iter().map(|key| rect(&rt, key)).collect();
        let sidebar_width = rt.state.sidebar_visible_width();

        rt.update(|state, tx| {
            state.set_ui_zoom(1.5, tx);
        });
        for _ in 0..3 {
            rt.frame(0.0);
        }
        assert_eq!(rt.zoom(), 1.5);
        // The view lays out in a window 1 / 1.5 as wide, drawn 1.5 times as large.
        assert!((rt.state.window_width - size.0 / 1.5).abs() < 1.0);
        let shell = rect(&rt, "shell");
        let on_screen = rt.to_window(shell);
        assert!(
            (on_screen[2] - size.0).abs() < 1.0,
            "the shell still fills the window"
        );

        for (key, unzoomed) in keys.iter().zip(&before).skip(1) {
            let zoomed = rt.to_window(rect(&rt, key));
            // Chrome with a fixed size keeps its points, so it draws 1.5 times as large.
            if *key == "sidebar" || *key == "ribbon" {
                assert!(
                    (zoomed[2] - unzoomed[2] * 1.5).abs() < 1.5,
                    "{key} widens with the zoom: {unzoomed:?} -> {zoomed:?}"
                );
            }
            if *key == "status-bar" {
                assert!(
                    (zoomed[3] - unzoomed[3] * 1.5).abs() < 1.5,
                    "{key} grows taller with the zoom: {unzoomed:?} -> {zoomed:?}"
                );
            }
        }
        assert_eq!(rt.state.sidebar_visible_width(), sidebar_width);
        // The device file keeps the real window, not the zoomed view's points.
        let window = rt.state.panels().window.expect("laid out");
        assert!((window.0 - size.0).abs() < 1.0 && (window.1 - size.1).abs() < 1.0);
        assert_eq!(rt.state.panels().ui_zoom, 1.5);
    }

    #[test]
    fn the_zoom_reaches_the_device_file_and_comes_back() {
        let dir = std::env::temp_dir().join(format!(
            "margen-zoom-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("device.toml");

        let mut state = State::open(vec![crate::fixture::root()], true);
        state.attach_device(Some(path.clone()));
        let mut rt = Runtime::new(state, view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(on_key);
        rt.poll = Some(poll);
        rt.frame(0.0);
        key(&mut rt, primary(Key::Command('='), false));
        key(&mut rt, primary(Key::Command('='), false));
        rt.state.flush_device();

        let text = std::fs::read_to_string(&path).expect("the device file is written");
        let settings = core_config::DeviceSettings::parse(&text)
            .expect("valid device TOML")
            .value;
        assert_eq!(settings.ui_zoom, 1.2, "{text}");
        assert!(text.contains("ui_zoom = 1.2"), "{text}");

        let mut next = State::open(vec![crate::fixture::root()], true);
        next.attach_device(Some(path));
        assert_eq!(
            next.ui_zoom(),
            1.2,
            "the next launch opens at the saved zoom"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
