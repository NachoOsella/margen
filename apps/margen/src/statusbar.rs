//! The status bar: a small secondary box anchored to the bottom-right of the workspace.

use rune::{El, row, text};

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

pub fn view(theme: &Theme, note: &LoadedNote, backlinks: usize) -> El {
    view_counts(
        theme,
        backlinks,
        note.document.properties.len(),
        note.document.word_count(&note.source),
        note.document.char_count(&note.source),
    )
}

/// The same box for an editor whose counts come from the live buffer.
pub fn view_counts(
    theme: &Theme,
    backlinks: usize,
    properties: usize,
    words: usize,
    characters: usize,
) -> El {
    row()
        .key("status-bar")
        .role("status")
        .label(i18n::t(Msg::DocumentStatistics))
        .pin(None, None, Some(0.0), Some(0.0))
        .h(theme::STATUS_HEIGHT)
        .pl(10.0)
        .pr(12.0)
        .gap(10.0)
        .items_center()
        .fill(theme.bg_secondary)
        .border_sides([1.0, 0.0, 0.0, 1.0], theme.modal_border)
        .corners([theme::STATUS_RADIUS, 0.0, 0.0, 0.0])
        .child(item(
            theme,
            &counted(backlinks, Msg::BacklinkOne, Msg::BacklinkMany),
        ))
        .child(item(
            theme,
            &counted(properties, Msg::PropertyOne, Msg::PropertyMany),
        ))
        .child(item(theme, &counted(words, Msg::WordOne, Msg::WordMany)))
        .child(item(
            theme,
            &counted(characters, Msg::CharacterOne, Msg::CharacterMany),
        ))
}

fn item(theme: &Theme, label: &str) -> El {
    text(label)
        .font(theme::status())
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
    use core_markdown::parse;

    const PITCH: &str = include_str!(
        "../../../fixtures/sample-vault/Pitches/Local LLMs make note-taking private again.md"
    );

    #[test]
    fn counts_match_obsidian_on_the_pitch_note() {
        let document = parse(PITCH);
        assert_eq!(document.properties.len(), 6);
        assert_eq!(document.word_count(PITCH), 297);
        assert_eq!(document.char_count(PITCH), 1710);

        // The reference screenshot shows 1,726: its copy of the note has CRLF line endings, and
        // Obsidian counts the stored text, so each of the body's 16 line breaks adds one.
        let crlf = PITCH.replace('\n', "\r\n");
        assert_eq!(parse(&crlf).char_count(&crlf), 1726);
        assert_eq!(parse(&crlf).word_count(&crlf), 297);
    }
}
