//! The ribbon: a narrow strip of vault-level actions on the far left.

use rune::{El, Icon, col};

use crate::i18n::{self, Lang, Msg, t};
use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::icon_button;

/// Two stacked cards: the study glyph for flashcards and the exam planner.
static CARDS: Icon = Icon {
    name: "margen-cards",
    view: 16.0,
    body: r#"<rect x="5.4" y="2.4" width="8.2" height="9.4" rx="1.4" stroke="currentColor"/>
        <path d="M3.6 4.6H3A1.4 1.4 0 0 0 1.6 6v6.2A1.4 1.4 0 0 0 3 13.6h6.2A1.4 1.4 0 0 0 10.6 12.2v-.6" stroke="currentColor" stroke-linecap="round"/>"#,
};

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

pub fn view(theme: &Theme, sidebar_open: bool) -> El {
    col()
        .key("ribbon")
        .role("toolbar")
        .label(t(Msg::Ribbon))
        .w(theme::RIBBON_WIDTH)
        .h_full()
        .fill(theme.bg_secondary)
        .py(4.0)
        .gap(theme::RIBBON_GAP)
        .items_center()
        .child(
            icon_button(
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
            .on_press_tx(|s: &mut crate::State, tx: &mut rune::Tx| {
                s.toggle_sidebar();
                let target = if s.sidebar_open {
                    "sidebar-toggle"
                } else {
                    "sidebar-rail-toggle"
                };
                tx.focus(target, tx.focus_visible());
            }),
        )
        .child(
            icon_button(theme, "ribbon-new-note", t(Msg::NewNote), &icons::FILE_PLUS)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, tx: &mut rune::Tx| {
                    state.new_note(tx);
                }),
        )
        .child(
            icon_button(theme, "ribbon-search", t(Msg::Search), &icons::SEARCH)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, tx: &mut rune::Tx| {
                    state.open_sidebar();
                    state.sidebar_panel = crate::sidebar::Panel::Search;
                    tx.focus("search-input", true);
                }),
        )
        .child(
            icon_button(theme, "ribbon-graph", t(Msg::GraphView), &icons::GRAPH)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, tx: &mut rune::Tx| {
                    let pane = crate::graph::open(state);
                    tx.focus(crate::graph::canvas_key(pane), true);
                }),
        )
        .child(
            icon_button(theme, "ribbon-zen", zen_label(), &crate::zen::ZEN)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, tx: &mut rune::Tx| {
                    state.toggle_zen_mode(tx);
                }),
        )
        .child(
            icon_button(theme, "ribbon-daily", t(Msg::DailyNotes), &icons::CALENDAR)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, tx: &mut rune::Tx| {
                    state.open_daily_note(tx);
                }),
        )
        .child(
            icon_button(theme, "ribbon-study", study_label(), &CARDS)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, _: &mut rune::Tx| {
                    state.open_planner();
                }),
        )
        .child(
            icon_button(theme, "ribbon-sync", t(Msg::GitHubSync), &icons::SYNC)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, tx: &mut rune::Tx| {
                    state.open_sync_panel(tx);
                }),
        )
        .child(
            icon_button(
                theme,
                "ribbon-command",
                t(Msg::CommandPalette),
                &icons::TERMINAL,
            )
            .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
            .on_press_tx(|state: &mut crate::State, _: &mut rune::Tx| {
                state.open_palette(crate::palette::Mode::Commands);
            }),
        )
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
    fn the_study_label_speaks_both_languages() {
        assert_eq!(study_label(), "Study");
        i18n::set(Language::Es);
        assert_eq!(study_label(), "Estudio");
        i18n::set(Language::En);
        assert_eq!(study_label(), "Study");
    }
}
