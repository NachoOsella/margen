//! The status bar: a small secondary box anchored to the bottom-right of the workspace.

use rune::{El, row, text};

use crate::theme::{self, Theme};
use crate::vault::LoadedNote;

pub fn view(theme: &Theme, note: &LoadedNote) -> El {
    view_counts(
        theme,
        note.document.properties.len(),
        note.document.word_count(&note.source),
        note.document.char_count(&note.source),
    )
}

/// The same box for an editor whose counts come from the live buffer.
pub fn view_counts(theme: &Theme, properties: usize, words: usize, characters: usize) -> El {
    row()
        .key("status-bar")
        .role("status")
        .label("Document statistics")
        .pin(None, None, Some(0.0), Some(0.0))
        .h(theme::STATUS_HEIGHT)
        .pl(10.0)
        .pr(12.0)
        .gap(10.0)
        .items_center()
        .fill(theme.bg_secondary)
        .border_sides([1.0, 0.0, 0.0, 1.0], theme.border)
        .corners([theme::STATUS_RADIUS, 0.0, 0.0, 0.0])
        .child(item(theme, &counted(properties, "property", "properties")))
        .child(item(theme, &counted(words, "word", "words")))
        .child(item(theme, &counted(characters, "character", "characters")))
}

fn item(theme: &Theme, label: &str) -> El {
    text(label)
        .font(theme::status())
        .color(theme.text_faint)
        .nowrap()
}

fn counted(value: usize, singular: &str, plural: &str) -> String {
    let noun = if value == 1 { singular } else { plural };
    format!("{} {noun}", grouped(value))
}

fn grouped(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(character);
    }
    out
}
