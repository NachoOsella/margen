//! The ribbon: a narrow strip of vault-level actions on the far left.

use rune::{El, Icon, Side, Tx, col, el, spacer};

use crate::State;
use crate::commands::hotkey;
use crate::i18n::{self, Lang, Msg, t};
use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::{icon_button, icon_toggle};

/// The study button's name: the planner behind it lists exams and progress.
fn study_label() -> &'static str {
    match i18n::active() {
        Lang::En => "Study",
        Lang::Es => "Estudio",
    }
}

/// The Zen button's name.
fn zen_label() -> &'static str {
    match i18n::active() {
        Lang::En => "Zen mode",
        Lang::Es => "Modo Zen",
    }
}

/// One ribbon slot: the shared icon button at the ribbon's size, with a subtle left-edge accent
/// indicator when its panel or mode is active.
///
/// Its tooltip opens to the right with the command's hotkey, so it never clips at the window's
/// left edge.
#[allow(clippy::too_many_arguments)]
fn slot(
    theme: &Theme,
    state: &State,
    key: &str,
    label: &str,
    command: Option<&str>,
    glyph: &'static Icon,
    active: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let keys = command.map(|id| hotkey(state, id)).unwrap_or_default();
    let button = icon_toggle(theme, key, label, glyph, active)
        .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
        .help_keys(keys)
        .help_side(Side::Right)
        .on_press_tx(on_press);
    // The toggle's own soft fill and accent icon mark it active; no edge bar repeats it.
    el().w(theme::RIBBON_WIDTH)
        .h(theme::RIBBON_BUTTON)
        .center()
        .child(button)
}

/// Vault actions sit at the top; the utilities that open a panel or change the whole window sit
/// at the bottom, as in Obsidian.
pub fn view(theme: &Theme, state: &State) -> El {
    let sidebar_open = state.sidebar_open;
    let search_active = sidebar_open && state.sidebar_panel == crate::sidebar::Panel::Search;
    let graph_active = state
        .panes
        .get(state.active_pane)
        .is_some_and(|pane| pane.active_tab().graph);
    let study_active = state.study.is_open();
    let sync_active = state.sync_ui.open;
    let palette_active = state.palette.mode == Some(crate::palette::Mode::Commands);
    let zen_active = state.zen.active;
    let ai_active = state.right.open && state.right.view == crate::rightpanel::View::Ai;

    let toggle = icon_button(
        theme,
        "sidebar-rail-toggle",
        if sidebar_open {
            t(Msg::CollapseSidebar)
        } else {
            t(Msg::ExpandSidebar)
        },
        &icons::SIDEBAR,
    )
    .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
    .help_keys(hotkey(state, core_config::commands::TOGGLE_LEFT_SIDEBAR))
    .help_side(Side::Right)
    .on_press_tx(|s: &mut State, tx: &mut Tx| {
        s.toggle_sidebar();
        let target = if s.sidebar_open {
            "sidebar-toggle"
        } else {
            "sidebar-rail-toggle"
        };
        tx.focus(target, tx.focus_visible());
    });
    let mut top = col()
        .gap(theme::RIBBON_GAP)
        .items_center()
        .child(slot(
            theme,
            state,
            "ribbon-new-note",
            t(Msg::NewNote),
            Some(core_config::commands::NEW_NOTE),
            &icons::FILE_PLUS,
            false,
            |state: &mut State, tx: &mut Tx| {
                state.new_note(tx);
            },
        ))
        .child(slot(
            theme,
            state,
            "ribbon-search",
            t(Msg::Search),
            Some(core_config::commands::SEARCH),
            &icons::SEARCH,
            search_active,
            |state: &mut State, tx: &mut Tx| {
                state.open_sidebar();
                state.sidebar_panel = crate::sidebar::Panel::Search;
                tx.focus("search-input", true);
            },
        ))
        .child(slot(
            theme,
            state,
            "ribbon-daily",
            t(Msg::DailyNotes),
            Some(core_config::commands::OPEN_DAILY_NOTE),
            &icons::CALENDAR,
            false,
            |state: &mut State, tx: &mut Tx| {
                state.open_daily_note(tx);
            },
        ))
        .child(slot(
            theme,
            state,
            "ribbon-graph",
            t(Msg::GraphView),
            Some(core_config::commands::OPEN_GRAPH),
            &icons::GRAPH,
            graph_active,
            |state: &mut State, tx: &mut Tx| {
                let pane = crate::graph::open(state);
                tx.focus(crate::graph::canvas_key(pane), true);
            },
        ))
        .child(slot(
            theme,
            state,
            "ribbon-study",
            study_label(),
            None,
            &icons::CARDS,
            study_active,
            |state: &mut State, _: &mut Tx| {
                state.open_planner();
            },
        ));
    if state.settings.config.ai.enabled {
        top = top.child(slot(
            theme,
            state,
            "ribbon:ai",
            crate::ai::strings::Label::Title.text(),
            Some(core_config::commands::OPEN_AI),
            &icons::SPARKLE,
            ai_active,
            move |state: &mut State, tx: &mut Tx| {
                if ai_active {
                    state.set_right_open(false, tx);
                } else {
                    state.open_ai_panel(tx);
                }
            },
        ));
    }
    let bottom = col()
        .gap(theme::RIBBON_GAP)
        .items_center()
        .child(slot(
            theme,
            state,
            "ribbon-sync",
            t(Msg::GitHubSync),
            Some(core_config::commands::SYNC),
            &icons::SYNC,
            sync_active,
            |state: &mut State, tx: &mut Tx| {
                state.open_sync_panel(tx);
            },
        ))
        .child(slot(
            theme,
            state,
            "ribbon-command",
            t(Msg::CommandPalette),
            Some(core_config::commands::COMMAND_PALETTE),
            &icons::TERMINAL,
            palette_active,
            |state: &mut State, _: &mut Tx| {
                state.open_palette(crate::palette::Mode::Commands);
            },
        ))
        .child(slot(
            theme,
            state,
            "ribbon-zen",
            zen_label(),
            Some("app:toggle-zen-mode"),
            &crate::zen::ZEN,
            zen_active,
            |state: &mut State, tx: &mut Tx| {
                state.toggle_zen_mode(tx);
            },
        ));
    col()
        .key("ribbon")
        .role("toolbar")
        .label(t(Msg::Ribbon))
        .w(theme::RIBBON_WIDTH)
        .h_full()
        .fill(theme.bg_secondary)
        .pb(10.0)
        .items_center()
        .child(
            el().w_full()
                .h(theme::SIDEBAR_HEADER_HEIGHT)
                .center()
                .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
                .child(toggle),
        )
        .child(top.pt(8.0))
        .child(spacer())
        .child(bottom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_config::Language;
    use rune::{Env, Runtime, Tx};
    use std::path::PathBuf;

    fn shell(vault: PathBuf) -> Runtime<crate::State> {
        let state = crate::State::open(vec![vault], true);
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn click(rt: &mut Runtime<crate::State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    /// Waits for the notes worker to answer, then paints the result.
    fn settle_notes(rt: &mut Runtime<crate::State>) {
        rt.update(|state, _| state.notes_settle(&mut Tx::default()));
        rt.frame(0.0);
    }

    /// A vault the ribbon's note actions can write to, cleaned up when the test ends.
    struct TempVault(PathBuf);

    impl TempVault {
        fn new(name: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("a clock after 1970")
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("margen-{name}-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&path).expect("the temp vault");
            Self(path)
        }
    }

    impl Drop for TempVault {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn every_ribbon_action_is_reachable() {
        let rt = shell(crate::fixture::root());
        let elements = rt.elements();
        for key in [
            "sidebar-rail-toggle",
            "ribbon-new-note",
            "ribbon-search",
            "ribbon-graph",
            "ribbon-zen",
            "ribbon-daily",
            "ribbon-study",
            "ribbon-sync",
            "ribbon-command",
        ] {
            let element = elements
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} is in the ribbon"));
            assert!(element.focusable, "{key} takes focus");
        }
        assert!(
            elements
                .iter()
                .all(|element| element.key.as_deref() != Some("ribbon-canvas")),
            "the canvas placeholder is gone"
        );
    }

    #[test]
    fn search_opens_the_sidebar_on_the_search_pane() {
        let mut rt = shell(crate::fixture::root());
        click(&mut rt, "sidebar-rail-toggle");
        assert!(!rt.state.sidebar_open);
        click(&mut rt, "ribbon-search");
        assert!(rt.state.sidebar_open, "the ribbon reopens the sidebar");
        assert_eq!(rt.state.sidebar_panel, crate::sidebar::Panel::Search);
        assert_eq!(rt.presented_focus_key(), Some("search-input"));
    }

    #[test]
    fn the_study_button_opens_the_planner() {
        let mut rt = shell(crate::fixture::root());
        assert!(!rt.state.study.is_open());
        click(&mut rt, "ribbon-study");
        assert!(rt.state.study.is_open(), "the planner overlay opens");
    }

    #[test]
    fn the_zen_button_hides_the_shell() {
        let mut rt = shell(crate::fixture::root());
        click(&mut rt, "ribbon-zen");
        assert!(rt.state.zen.active);
        assert!(rt.find("ribbon").is_none());
        assert!(rt.find("zen-exit").is_some());
    }

    #[test]
    fn the_new_note_and_daily_buttons_reach_the_worker() {
        let vault = TempVault::new("ribbon-notes");
        std::fs::write(vault.0.join("Home.md"), "# Home\n").expect("the vault note");
        let mut rt = shell(vault.0.clone());

        click(&mut rt, "ribbon-new-note");
        settle_notes(&mut rt);
        assert_eq!(
            rt.state.panes[0].active_tab().title(),
            "Untitled",
            "the new note opens"
        );
        assert!(vault.0.join("Untitled.md").is_file());

        click(&mut rt, "ribbon-daily");
        settle_notes(&mut rt);
        let daily = std::fs::read_dir(&vault.0)
            .expect("the vault folder")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .find(|name| name.len() == "YYYY-MM-DD.md".len() && name.ends_with(".md"))
            .expect("the daily note is created");
        assert!(
            daily.contains('-'),
            "the daily note is named by date: {daily}"
        );
    }

    #[test]
    fn active_panels_highlight_their_ribbon_buttons() {
        let mut rt = shell(crate::fixture::root());
        let soft = rt.state.theme(true).accent_soft;

        click(&mut rt, "ribbon-search");
        let search_btn = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("ribbon-search"))
            .expect("ribbon-search");
        assert_eq!(search_btn.fill, soft);

        click(&mut rt, "ribbon-graph");
        let graph_btn = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("ribbon-graph"))
            .expect("ribbon-graph");
        assert_eq!(graph_btn.fill, soft);
    }

    /// Rests the pointer on `key` past the tooltip delay and returns the tooltip and its box.
    fn hover(rt: &mut Runtime<crate::State>, key: &str) -> Option<(String, [f32; 4])> {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.frame(2.0);
        rt.frame(2.1);
        rt.help_tooltip()
            .map(|(text, rect)| (text.to_owned(), rect))
    }

    #[test]
    fn ribbon_tooltips_open_to_the_right_with_the_hotkey() {
        let mut rt = shell(crate::fixture::root());
        let (text, rect) = hover(&mut rt, "ribbon-search").expect("a tooltip");
        assert!(text.starts_with("Search"), "{text}");
        let keys = crate::commands::hotkey(&rt.state, core_config::commands::SEARCH);
        assert!(!keys.is_empty());
        assert!(text.ends_with(keys.last().unwrap().as_str()), "{text}");
        assert!(
            rect[0] >= theme::RIBBON_WIDTH,
            "it opens right of the ribbon, inside the window: {rect:?}"
        );
    }

    #[test]
    fn ribbon_tooltips_speak_spanish() {
        let mut rt = shell(crate::fixture::root());
        rt.update(|state, _| {
            state.preview_setting(|config| config.general.language = Language::Es)
        });
        rt.frame(0.0);
        let (text, _) = hover(&mut rt, "ribbon-graph").expect("a tooltip");
        assert!(text.starts_with("Vista de grafo"), "{text}");
        i18n::set(Language::En);
    }

    #[test]
    fn keyboard_focus_opens_no_tooltip() {
        let mut rt = shell(crate::fixture::root());
        rt.update(|_, tx| tx.focus("ribbon-graph", true));
        rt.frame(0.0);
        rt.frame(2.0);
        assert_eq!(rt.presented_focus_key(), Some("ribbon-graph"));
        assert!(rt.help_tooltip().is_none());
        let button = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("ribbon-graph"))
            .expect("the graph button");
        assert_ne!(button.border_color, Some(rt.state.theme(true).accent));
    }

    #[test]
    fn the_study_label_speaks_both_languages() {
        assert_eq!(study_label(), "Study");
        i18n::set(Language::Es);
        assert_eq!(study_label(), "Estudio");
        i18n::set(Language::En);
        assert_eq!(study_label(), "Study");
    }
}
