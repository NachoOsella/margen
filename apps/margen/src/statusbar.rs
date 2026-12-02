//! The status bar: a small secondary box anchored to the bottom-right of the workspace.

use rune::{Color, El, Tx, el, row, text};

use crate::State;
use crate::commands::Command;
use crate::i18n::{self, Msg, fill};
use crate::theme::{self, Theme};
use crate::vault::LoadedNote;

/// The status bar's commands. Obsidian binds no default hotkey, so users add one in settings.
pub fn commands() -> Vec<Command> {
    vec![Command::new(
        "app:toggle-status-bar",
        "Toggle status bar",
        |state, _| state.status_bar_open = !state.status_bar_open,
    )]
}

#[allow(dead_code)]
pub fn view(theme: &Theme, note: &LoadedNote, backlinks: usize) -> El {
    view_with_sync(
        theme,
        note,
        backlinks,
        crate::sync::SyncStatus::Disconnected,
    )
}

/// Status bar including the vault's sync indicator.
pub fn view_with_sync(
    theme: &Theme,
    note: &LoadedNote,
    backlinks: usize,
    sync: crate::sync::SyncStatus,
) -> El {
    view_counts_with_sync(
        theme,
        backlinks,
        note.document.properties.len(),
        note.document.word_count(&note.source),
        note.document.char_count(&note.source),
        sync,
    )
}

/// The same box for an editor whose counts come from the live buffer.
#[allow(dead_code)]
pub fn view_counts(
    theme: &Theme,
    backlinks: usize,
    properties: usize,
    words: usize,
    characters: usize,
) -> El {
    view_counts_with_sync(
        theme,
        backlinks,
        properties,
        words,
        characters,
        crate::sync::SyncStatus::Disconnected,
    )
}

/// Live-buffer counts including the vault's sync status.
pub fn view_counts_with_sync(
    theme: &Theme,
    backlinks: usize,
    properties: usize,
    words: usize,
    characters: usize,
    _sync: crate::sync::SyncStatus,
) -> El {
    row()
        .key("status-bar")
        .role("status")
        .label(i18n::t(Msg::DocumentStatistics))
        .pin(None, None, Some(0.0), Some(0.0))
        .h(theme::STATUS_HEIGHT)
        .pl(4.0)
        .pr(12.0)
        .gap(8.0)
        .items_center()
        .fill(theme.bg_secondary)
        .border_sides([1.0, 0.0, 0.0, 1.0], theme.modal_border)
        .corners([theme::STATUS_RADIUS, 0.0, 0.0, 0.0])
        .child(backlink_count(theme, backlinks))
        .child(dot(theme))
        .child(item(
            theme,
            &counted(properties, Msg::PropertyOne, Msg::PropertyMany),
        ))
        .child(dot(theme))
        .child(item(theme, &counted(words, Msg::WordOne, Msg::WordMany)))
        .child(dot(theme))
        .child(item(
            theme,
            &counted(characters, Msg::CharacterOne, Msg::CharacterMany),
        ))
}

/// The backlinks count is the box's one control: it opens the right sidebar on them.
fn backlink_count(theme: &Theme, backlinks: usize) -> El {
    let label = counted(backlinks, Msg::BacklinkOne, Msg::BacklinkMany);
    el().key("status-backlinks")
        .role("button")
        .label(label.clone())
        .focusable(true)
        .press_on_return()
        .h(theme::STATUS_HEIGHT - 4.0)
        .px(5.0)
        .center()
        .radius(4.0)
        .fill(Color::TRANSPARENT)
        .hover_group_pointer()
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press_tx(|state: &mut State, _: &mut Tx| {
            state.show_right_view(crate::rightpanel::View::Backlinks);
        })
        .child(
            text(label)
                .font(theme.status())
                .color(theme.text_muted)
                .group_color(theme.text_normal)
                .nowrap(),
        )
}

/// The quiet separator between two counts.
fn dot(theme: &Theme) -> El {
    el().size(3.0, 3.0)
        .radius(1.5)
        .fill(theme.text_faint.alpha(0.55))
        .a11y_hidden()
}

fn item(theme: &Theme, label: &str) -> El {
    text(label)
        .font(theme.status())
        .color(theme.text_faint)
        .nowrap()
}

fn counted(value: usize, singular: Msg, plural: Msg) -> String {
    fill(if value == 1 { singular } else { plural }, &grouped(value))
}

fn grouped(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(i18n::group_separator());
        }
        out.push(character);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn the_box_stays_pinned_to_the_bottom_right_corner() {
        let rt = shell();
        let (status, _) = rt.presented("status-bar").expect("status bar is laid out");
        assert_eq!(
            status[0] + status[2],
            1500.0,
            "the box meets the right edge"
        );
        assert_eq!(
            status[1] + status[3],
            844.0,
            "the box meets the bottom edge"
        );
        assert!(status[2] > 0.0 && status[3] > 0.0);
    }

    #[test]
    fn the_backlink_count_is_a_button_that_opens_the_right_sidebar() {
        let mut rt = shell();
        assert!(!rt.state.right.open);
        let elements = rt.elements();
        let element = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("status-backlinks"))
            .expect("the backlinks count is in the box");
        assert_eq!(element.role, "button");
        assert!(
            element
                .label
                .as_deref()
                .is_some_and(|label| label.contains("backlink")),
            "the button is named by its count"
        );

        click(&mut rt, "status-backlinks");
        assert!(rt.state.right.open, "the click opens the right sidebar");
        assert_eq!(rt.state.right.view, crate::rightpanel::View::Backlinks);
    }

    const PITCH: &str = include_str!(
        "../../../fixtures/sample-vault/Pitches/Local LLMs make note-taking private again.md"
    );

    #[test]
    fn counts_match_obsidian_on_the_pitch_note() {
        let document = core_markdown::parse(PITCH);
        assert_eq!(document.properties.len(), 6);
        assert_eq!(document.word_count(PITCH), 297);
        assert_eq!(document.char_count(PITCH), 1710);

        // The reference screenshot shows 1,726: its copy of the note has CRLF line endings, and
        // Obsidian counts the stored text, so each of the body's 16 line breaks adds one.
        let crlf = PITCH.replace('\n', "\r\n");
        assert_eq!(core_markdown::parse(&crlf).char_count(&crlf), 1726);
        assert_eq!(core_markdown::parse(&crlf).word_count(&crlf), 297);
    }
}
