//! The shortcuts and flashcard-syntax reference: one modal with the keys the shell answers to
//! and the Markdown that writes study cards.
//!
//! The shortcut rows read the live bindings, so a key the user rebound in settings, or removed,
//! shows what it does now. The study rows are fixed: the session overlay handles those keys
//! itself and they cannot be rebound.

use rune::{Color, El, ScrollSpec, Tx, col, el, icon, row, text};

use crate::commands::Command;
use crate::i18n::{self, Lang};
use crate::icons;
use crate::theme::{self, Theme};
use crate::{State, pane_viewport};

/// The command that opens this reference.
pub const OPEN_HELP: &str = "app:help";

/// The close button the modal focuses when it opens.
pub const CLOSE_KEY: &str = "help:close";

/// The modal is wide enough for a code sample and the sentence that explains it.
const MODAL_WIDTH: f32 = 640.0;
/// The body never passes this height, however tall the window is.
const BODY_MAX_HEIGHT: f32 = 660.0;
/// Headroom the header, the body's padding and the window margins take from the body.
const BODY_MARGIN: f32 = 148.0;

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

/// The modal's name, which is also its accessible label.
fn title() -> &'static str {
    label("Keyboard shortcuts & syntax help", "Atajos y sintaxis")
}

/// The commands this modal adds to the palette.
pub fn commands() -> Vec<Command> {
    vec![Command::new(
        OPEN_HELP,
        "Keyboard shortcuts & syntax help",
        |state, tx| {
            state.open_help();
            tx.focus_when_shown(CLOSE_KEY, true);
        },
    )]
}

impl State {
    /// Shows the reference. Any open pane menu steps aside.
    pub fn open_help(&mut self) {
        self.more_menu = None;
        self.tab_menu = None;
        self.help_open = true;
    }

    /// Hides the reference. The caller puts focus back where the reader was.
    pub fn close_help(&mut self) {
        self.help_open = false;
    }
}

/// The reference overlay, or nothing while it is closed.
pub fn view(theme: &Theme, state: &State) -> Option<El> {
    if !state.help_open {
        return None;
    }
    let overlay = col()
        .key("help:overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(theme.scrim())
        .child(modal(theme, state));
    Some(crate::motion::popover(overlay))
}

fn modal(theme: &Theme, state: &State) -> El {
    col()
        .key("help:modal")
        .role("dialog")
        .label(title())
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            dismiss(state, tx);
        })
        .w_frac(0.9)
        .max_w(MODAL_WIDTH)
        .radius(theme::DIALOG_RADIUS)
        .clip_rounded(theme::DIALOG_RADIUS)
        .fill(theme.bg_primary)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.modal_shadow())
        .child(header(theme))
        .child(body(theme, state))
}

fn dismiss(state: &mut State, tx: &mut Tx) {
    state.close_help();
    tx.focus(pane_viewport(state.active_pane), true);
}

fn header(theme: &Theme) -> El {
    row()
        .w_full()
        .px(theme::DIALOG_PAD)
        .pt(16.0)
        .pb(10.0)
        .gap(8.0)
        .items_center()
        .child(icon(&icons::KEYBOARD, theme::ICON_SIZE).color(theme.accent))
        .child(
            text(title())
                .font(theme.ui_at(15.0, 600.0))
                .color(theme.text_normal)
                .grow(1.0)
                .truncate(),
        )
        .child(close_button(theme))
}

fn close_button(theme: &Theme) -> El {
    el().key(CLOSE_KEY)
        .role("button")
        .label(i18n::t(i18n::Msg::Close))
        .focusable(true)
        .press_on_return()
        .size(26.0, 26.0)
        .center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.92)
        .focus_border(theme.accent)
        .on_press_tx(|state: &mut State, tx: &mut Tx| dismiss(state, tx))
        .child(icon(&icons::CLOSE, 15.0).color(theme.text_muted))
}

fn body(theme: &Theme, state: &State) -> El {
    // The reference is taller than a laptop window, so its body scrolls and stops at what the
    // window can spare. `window_height` is zero until the first layout; the cap covers that.
    let window = if state.window_height > 0.0 {
        state.window_height
    } else {
        BODY_MAX_HEIGHT + BODY_MARGIN
    };
    let max_height = (window - BODY_MARGIN).clamp(240.0, BODY_MAX_HEIGHT);
    col()
        .w_full()
        .px(theme::DIALOG_PAD)
        .pb(18.0)
        .gap(16.0)
        .max_h(max_height)
        .scroll(ScrollSpec::default())
        .child(shortcuts(theme, state))
        .child(study_keys(theme))
        .child(syntax(theme))
}

fn shortcuts(theme: &Theme, state: &State) -> El {
    let mut section = section_block(theme, label("Navigation and editor", "Navegación y editor"));
    for (id, en, es) in [
        (
            core_config::commands::QUICK_SWITCHER,
            "Quick switcher",
            "Cambio rápido",
        ),
        (
            core_config::commands::COMMAND_PALETTE,
            "Command palette",
            "Paleta de comandos",
        ),
        (
            core_config::commands::SEARCH,
            "Search all files",
            "Buscar en todos los archivos",
        ),
        (core_config::commands::NEW_NOTE, "New note", "Nueva nota"),
        (
            core_config::commands::OPEN_DAILY_NOTE,
            "Today's daily note",
            "Nota diaria de hoy",
        ),
        (
            core_config::commands::TOGGLE_READING_VIEW,
            "Toggle reading view",
            "Alternar la vista de lectura",
        ),
        (
            core_config::commands::FIND,
            "Find in note",
            "Buscar en la nota",
        ),
        (
            core_config::commands::REPLACE,
            "Find and replace",
            "Buscar y reemplazar",
        ),
        (
            core_config::commands::SPLIT_RIGHT,
            "Split right",
            "Dividir a la derecha",
        ),
        (
            crate::zen::TOGGLE_ZEN,
            "Toggle Zen mode",
            "Alternar modo Zen",
        ),
        (core_config::commands::SETTINGS, "Settings", "Ajustes"),
    ] {
        section = section.child(shortcut(
            theme,
            label(en, es),
            &crate::commands::hotkey(state, id),
        ));
    }
    section
}

fn study_keys(theme: &Theme) -> El {
    let mut section = section_block(theme, label("Study mode", "Modo estudio"));
    for (keys, en, es) in [
        (
            &["space", "enter"][..],
            "Reveal the answer",
            "Mostrar la respuesta",
        ),
        (&["1 - 4"][..], "Rate the card", "Calificar la tarjeta"),
        (&["s"][..], "Skip / defer the card", "Posponer la tarjeta"),
        (
            &["o"][..],
            "Open the source note",
            "Abrir la nota de origen",
        ),
        (
            &["r"][..],
            "Retry saving a rating",
            "Reintentar guardar una calificación",
        ),
        (&["esc"][..], "Close the session", "Cerrar la sesión"),
    ] {
        let caps: Vec<String> = keys.iter().map(|key| (*key).to_owned()).collect();
        section = section.child(shortcut(theme, label(en, es), &caps));
    }
    section
}

fn syntax(theme: &Theme) -> El {
    let mut section = section_block(theme, label("Flashcard syntax", "Sintaxis de tarjetas"));
    for (code, en, es) in [
        (
            "#flashcards",
            "The tag that makes a note hold cards.",
            "La etiqueta que convierte una nota en tarjetas.",
        ),
        (
            "Question :: Answer",
            "One card from one line.",
            "Una tarjeta a partir de una línea.",
        ),
        (
            "Answer ::: Question",
            "Two cards, one in each direction.",
            "Dos tarjetas, una en cada dirección.",
        ),
        (
            "?",
            "A line holding only ? joins the lines around it into one card.",
            "Una línea con solo ? une las líneas de alrededor en una tarjeta.",
        ),
        (
            "==hidden==",
            "One cloze card per highlighted blank.",
            "Una tarjeta de huecos por cada hueco resaltado.",
        ),
        (
            "#flashcards/headings",
            "Each heading becomes a card.",
            "Cada encabezado se convierte en una tarjeta.",
        ),
    ] {
        section = section.child(sample(theme, code, label(en, es)));
    }
    section
}

fn section_block(theme: &Theme, title: &str) -> El {
    col()
        .w_full()
        .gap(2.0)
        .child(
            text(title)
                .font(theme.ui_at(12.0, 600.0))
                .color(theme.text_faint)
                .w_full()
                .mb(4.0),
        )
        .child(rule(theme))
}

fn rule(theme: &Theme) -> El {
    el().w_full().h(1.0).mb(4.0).fill(theme.border)
}

fn shortcut(theme: &Theme, name: &str, caps: &[String]) -> El {
    let mut line = row()
        .w_full()
        .min_h(theme::MENU_ROW_HEIGHT - 4.0)
        .py(1.0)
        .gap(8.0)
        .items_center()
        .child(
            text(name)
                .font(theme.ui(400.0))
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    if caps.is_empty() {
        // A command without a shortcut says so rather than leaving the row half empty.
        line = line.child(
            text(i18n::t(i18n::Msg::NotBound))
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .nowrap(),
        );
    }
    for cap in caps {
        line = line.child(keycap(theme, cap));
    }
    line
}

fn keycap(theme: &Theme, cap: &str) -> El {
    el().h(20.0)
        .min_w(20.0)
        .px(5.0)
        .radius(4.0)
        .fill(theme.tint)
        .border_sides([1.0, 1.0, 2.0, 1.0], theme.border)
        .center()
        .child(
            text(cap.to_owned())
                .font(theme::palette_meta())
                .color(theme.text_muted)
                .nowrap(),
        )
}

fn sample(theme: &Theme, code: &str, description: &str) -> El {
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .py(3.0)
        .child(
            el().min_w(200.0)
                .px(6.0)
                .py(3.0)
                .radius(4.0)
                .fill(theme.code_bg)
                .child(
                    text(code.to_owned())
                        .font(theme.mono_at(12.0))
                        .color(theme.text_normal)
                        .nowrap(),
                ),
        )
        .child(
            text(description)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_config::Language;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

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

    fn texts(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|element| element.text.clone())
            .collect()
    }

    #[test]
    fn the_command_opens_the_reference_and_escape_closes_it() {
        let mut rt = shell();
        assert!(!rt.state.help_open);
        assert!(rt.find("help:modal").is_none());

        rt.update(|state, tx| crate::commands::run(state, OPEN_HELP, tx));
        rt.frame(0.0);
        assert!(rt.state.help_open);
        assert!(rt.find("help:modal").is_some(), "the modal is laid out");
        assert!(rt.find(CLOSE_KEY).is_some(), "the close button is there");
        let shown = texts(&rt);
        for expected in [
            "Navigation and editor",
            "Study mode",
            "Flashcard syntax",
            "#flashcards",
            "==hidden==",
        ] {
            assert!(
                shown.iter().any(|text| text == expected),
                "the reference shows {expected}"
            );
        }

        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert!(!rt.state.help_open, "Escape dismisses the reference");
        assert!(rt.find("help:modal").is_none());
        assert_eq!(
            rt.presented_focus_key(),
            Some(&pane_viewport(rt.state.active_pane)[..]),
            "focus returns to the note"
        );
    }

    #[test]
    fn the_close_button_dismisses_the_reference() {
        let mut rt = shell();
        rt.update(|state, _| state.open_help());
        rt.frame(0.0);
        click(&mut rt, CLOSE_KEY);
        assert!(!rt.state.help_open);
        assert!(rt.find("help:modal").is_none());
    }

    #[test]
    fn the_reference_lists_the_live_binding_and_the_zen_command() {
        let mut rt = shell();
        rt.update(|state, _| state.open_help());
        rt.frame(0.0);
        let shown = texts(&rt);
        assert!(
            shown.iter().any(|text| text == "Ctrl" || text == "Mod"),
            "the shortcuts show a keycap"
        );
        assert!(
            shown.iter().any(|text| text == "Toggle Zen mode"),
            "Zen mode is documented"
        );
        assert!(
            rt.state.command(OPEN_HELP).is_some(),
            "the palette lists the reference"
        );
    }

    #[test]
    fn the_reference_speaks_both_languages() {
        assert_eq!(
            text_in(Lang::En, "Flashcard syntax", "Sintaxis de tarjetas"),
            "Flashcard syntax"
        );
        i18n::set(Language::Es);
        assert_eq!(
            label("Flashcard syntax", "Sintaxis de tarjetas"),
            "Sintaxis de tarjetas"
        );
        assert_eq!(i18n::t(i18n::Msg::Close), "Cerrar");
        i18n::set(Language::En);
        assert_eq!(
            label("Flashcard syntax", "Sintaxis de tarjetas"),
            "Flashcard syntax"
        );
    }
}
