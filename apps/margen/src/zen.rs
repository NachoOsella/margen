//! Zen mode: the note and nothing else.
//!
//! Entering Zen hides the ribbon and both sidebars, and the status box with them, keeping the
//! panel states it found. Leaving restores exactly those states, so a reader who worked with the
//! explorer closed and the right sidebar open gets the same window back. The mode is transient:
//! it never writes the device file, so quitting inside Zen does not collapse the panels on the
//! next launch.

use rune::{El, Icon, Tx, el, icon, text};

use crate::commands::Command;
use crate::i18n::{self, Lang};
use crate::theme::Theme;
use crate::{State, pane_viewport};

/// The command that turns Zen mode on and off.
pub const TOGGLE_ZEN: &str = "app:toggle-zen-mode";

/// The floating button's distance from the window's right and bottom edges.
const EDGE: f32 = 16.0;

/// The floating button's height; its radius is half of it.
const PILL_HEIGHT: f32 = 28.0;

/// Corner brackets that pull the frame in: the ribbon's Zen glyph.
pub static ZEN: Icon = Icon {
    name: "margen-zen",
    view: 16.0,
    body: r#"<path d="M2.5 6V3.8a1.3 1.3 0 0 1 1.3-1.3H6M10 2.5h2.2a1.3 1.3 0 0 1 1.3 1.3V6M13.5 10v2.2a1.3 1.3 0 0 1-1.3 1.3H10M6 13.5H3.8a1.3 1.3 0 0 1-1.3-1.3V10" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// The panel states Zen mode hides and gives back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Panels {
    sidebar_open: bool,
    right_open: bool,
    status_bar_open: bool,
}

/// Whether Zen mode is on, and the panels it hid.
#[derive(Debug, Default)]
pub struct ZenState {
    pub active: bool,
    prior: Option<Panels>,
}

/// Text the shared catalog does not hold yet, in the language of `lang`.
fn text_in(lang: Lang, en: &'static str, es: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::Es => es,
    }
}

fn label(en: &'static str, es: &'static str) -> &'static str {
    text_in(i18n::active(), en, es)
}

/// The commands Zen mode adds to the palette.
pub fn commands() -> Vec<Command> {
    vec![Command::new(TOGGLE_ZEN, "Toggle Zen mode", |state, tx| {
        state.toggle_zen_mode(tx);
    })]
}

impl State {
    /// Turns Zen mode on or off, hiding and restoring the shell's panels around the note.
    pub fn toggle_zen_mode(&mut self, tx: &mut Tx) {
        if self.zen.active {
            self.exit_zen(tx);
        } else {
            self.zen.prior = Some(Panels {
                sidebar_open: self.sidebar_open,
                right_open: self.right.open,
                status_bar_open: self.status_bar_open,
            });
            self.zen.active = true;
            self.close_more();
            self.close_tab_menu();
            self.sidebar_open = false;
            self.right.open = false;
            self.status_bar_open = false;
            // The ribbon button that was pressed is gone: the note takes the keyboard.
            tx.focus(pane_viewport(self.active_pane), true);
        }
    }

    fn exit_zen(&mut self, tx: &mut Tx) {
        let prior = self.zen.prior.take().unwrap_or(Panels {
            sidebar_open: true,
            right_open: false,
            status_bar_open: true,
        });
        self.zen.active = false;
        self.sidebar_open = prior.sidebar_open;
        self.right.open = prior.right_open;
        self.status_bar_open = prior.status_bar_open;
        tx.focus(pane_viewport(self.active_pane), true);
    }
}

/// The floating way out while Zen mode is on. It sits at the bottom-right corner, where the
/// hidden status box was, so it never covers the tab strip's controls or the header above the
/// note.
pub fn exit_pill(theme: &Theme) -> El {
    let label = label("Exit Zen", "Salir de Zen");
    el().key("zen-exit")
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .pin(None, None, Some(EDGE), Some(EDGE))
        .h(PILL_HEIGHT)
        .pl(10.0)
        .pr(12.0)
        .gap(7.0)
        .items_center()
        .radius(PILL_HEIGHT / 2.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .hover_group_pointer()
        .hover_fill(theme.control_hover)
        .hover_border(theme.text_faint)
        .press_fill(theme.control_press)
        .press_scale(0.96)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .box_shadow(theme.menu_shadow())
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.toggle_zen_mode(tx))
        .child(
            icon(&ZEN, 14.0)
                .color(theme.accent)
                .group_color(theme.accent),
        )
        .child(
            text(label)
                .font(theme.ui(500.0))
                .color(theme.text_muted)
                .group_color(theme.text_normal)
                .nowrap(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_config::Language;
    use rune::{Env, Runtime};

    fn shell() -> Runtime<State> {
        let state = State::open(vec![crate::fixture::root()], true);
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    #[test]
    fn the_ribbon_button_hides_the_panels_and_the_pill_gives_them_back() {
        let mut rt = shell();
        assert!(!rt.state.zen.active);
        assert!(rt.state.sidebar_open);
        assert!(!rt.state.right.open);
        assert!(rt.find("status-bar").is_some());

        click(&mut rt, "ribbon-zen");
        assert!(rt.state.zen.active, "the ribbon button enters Zen mode");
        assert!(!rt.state.sidebar_open);
        assert!(!rt.state.status_bar_open);
        assert!(!rt.state.right.open);
        assert!(rt.find("ribbon").is_none(), "the ribbon is hidden");
        assert!(rt.find("sidebar").is_none(), "the sidebar is hidden");
        assert!(rt.find("status-bar").is_none(), "the status box is hidden");
        assert!(rt.find("zen-exit").is_some(), "the way out floats on top");

        click(&mut rt, "zen-exit");
        assert!(!rt.state.zen.active);
        assert!(rt.state.sidebar_open, "the explorer comes back");
        assert!(rt.state.status_bar_open, "the status box comes back");
        assert!(!rt.state.right.open, "a closed right sidebar stays closed");
        assert!(rt.find("ribbon").is_some());
        assert!(rt.find("status-bar").is_some());
        assert!(rt.find("zen-exit").is_none());
    }

    #[test]
    fn the_exit_pill_covers_no_control_at_the_smallest_window() {
        for size in [(1500.0, 844.0), (900.0, 600.0)] {
            let mut rt = shell();
            rt.set_viewport(size, 1.0);
            rt.frame(0.0);
            click(&mut rt, "ribbon-zen");
            let elements = rt.elements();
            let pill = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("zen-exit"))
                .expect("the pill")
                .rect;
            assert!(pill[0] + pill[2] <= size.0 && pill[1] + pill[3] <= size.1);
            for element in &elements {
                let key = element.key.as_deref().unwrap_or("");
                if !element.focusable || key == "zen-exit" || key.ends_with("note-viewport") {
                    continue;
                }
                if key.ends_with(":editor") {
                    continue;
                }
                let r = element.rect;
                let overlaps = r[0] < pill[0] + pill[2]
                    && pill[0] < r[0] + r[2]
                    && r[1] < pill[1] + pill[3]
                    && pill[1] < r[1] + r[3];
                assert!(!overlaps, "{key} lies under the Exit Zen pill at {size:?}");
            }
        }
    }

    #[test]
    fn leaving_zen_restores_the_right_sidebar_it_hid() {
        let mut rt = shell();
        rt.update(|state, _| state.right.open = true);
        rt.frame(0.0);
        click(&mut rt, "ribbon-zen");
        assert!(!rt.state.right.open);
        click(&mut rt, "zen-exit");
        assert!(rt.state.right.open, "an open right sidebar comes back open");
    }

    #[test]
    fn the_command_toggles_zen_mode() {
        let mut rt = shell();
        let command = rt
            .state
            .command(TOGGLE_ZEN)
            .expect("the registry lists the Zen command");
        assert_eq!(command.title(), "Toggle Zen mode");
        click(&mut rt, "ribbon-zen");
        assert!(rt.state.zen.active);
        click(&mut rt, "zen-exit");
        assert!(!rt.state.zen.active);
    }

    #[test]
    fn the_pill_speaks_both_languages() {
        assert_eq!(text_in(Lang::En, "Exit Zen", "Salir de Zen"), "Exit Zen");
        assert_eq!(
            text_in(Lang::Es, "Exit Zen", "Salir de Zen"),
            "Salir de Zen"
        );
        i18n::set(Language::Es);
        assert_eq!(label("Exit Zen", "Salir de Zen"), "Salir de Zen");
        i18n::set(Language::En);
        assert_eq!(label("Exit Zen", "Salir de Zen"), "Exit Zen");
    }
}
