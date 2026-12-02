//! The ribbon: a narrow strip of vault-level actions on the far left.

use rune::{El, Icon, Tx, col, el, spacer};

use crate::State;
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
fn slot(
    theme: &Theme,
    key: &str,
    label: &str,
    glyph: &'static Icon,
    active: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let button = icon_toggle(theme, key, label, glyph, active)
        .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
        .on_press_tx(on_press);
    let mut row = el()
        .w(theme::RIBBON_WIDTH)
        .h(theme::RIBBON_BUTTON)
        .center()
        .child(button);
    if active {
        row = row.child(
            el().absolute(0.0, (theme::RIBBON_BUTTON - 16.0) / 2.0)
                .w(2.0)
                .h(16.0)
                .corners([0.0, 1.0, 1.0, 0.0])
                .fill(theme.accent)
                .a11y_hidden(),
        );
    }
    row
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
    .on_press_tx(|s: &mut State, tx: &mut Tx| {
        s.toggle_sidebar();
        let target = if s.sidebar_open {
            "sidebar-toggle"
        } else {
            "sidebar-rail-toggle"
        };
        tx.focus(target, tx.focus_visible());
    });
    let top = col()
        .gap(theme::RIBBON_GAP)
        .items_center()
        .child(slot(
            theme,
            "ribbon-new-note",
            t(Msg::NewNote),
            &icons::FILE_PLUS,
            false,
            |state: &mut State, tx: &mut Tx| {
                state.new_note(tx);
            },
        ))
        .child(slot(
            theme,
            "ribbon-search",
            t(Msg::Search),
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
            "ribbon-daily",
            t(Msg::DailyNotes),
            &icons::CALENDAR,
            false,
            |state: &mut State, tx: &mut Tx| {
                state.open_daily_note(tx);
            },
        ))
        .child(slot(
            theme,
            "ribbon-graph",
            t(Msg::GraphView),
            &icons::GRAPH,
            graph_active,
            |state: &mut State, tx: &mut Tx| {
                let pane = crate::graph::open(state);
                tx.focus(crate::graph::canvas_key(pane), true);
            },
        ))
        .child(slot(
            theme,
            "ribbon-study",
            study_label(),
            &icons::CARDS,
            study_active,
            |state: &mut State, _: &mut Tx| {
                state.open_planner();
            },
        ));
    let bottom = col()
        .gap(theme::RIBBON_GAP)
        .items_center()
        .child(slot(
            theme,
            "ribbon-sync",
            t(Msg::GitHubSync),
            &icons::SYNC,
            sync_active,
            |state: &mut State, tx: &mut Tx| {
                state.open_sync_panel(tx);
            },
        ))
        .child(slot(
            theme,
            "ribbon-command",
            t(Msg::CommandPalette),
            &icons::TERMINAL,
            palette_active,
            |state: &mut State, _: &mut Tx| {
                state.open_palette(crate::palette::Mode::Commands);
            },
        ))
        .child(slot(
            theme,
            "ribbon-zen",
            zen_label(),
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
        .pt(6.0)
        .pb(10.0)
        .gap(theme::RIBBON_GAP)
        .items_center()
        .child(toggle)
        .child(el().w(18.0).h(1.0).my(2.0).fill(theme.border).a11y_hidden())
        .child(top)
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

    #[test]
    fn the_study_label_speaks_both_languages() {
        assert_eq!(study_label(), "Study");
        i18n::set(Language::Es);
        assert_eq!(study_label(), "Estudio");
        i18n::set(Language::En);
        assert_eq!(study_label(), "Study");
    }
}
