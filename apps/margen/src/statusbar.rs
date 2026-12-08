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
        0.0,
    )
}

/// Status bar including the vault's sync indicator.
pub fn view_with_sync(
    theme: &Theme,
    note: &LoadedNote,
    backlinks: usize,
    sync: crate::sync::SyncStatus,
    room: f32,
) -> El {
    view_counts_fitted(
        theme,
        backlinks,
        note.document.properties.len(),
        note.document.word_count(&note.source),
        note.document.char_count(&note.source),
        sync,
        room,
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
    sync: crate::sync::SyncStatus,
) -> El {
    view_counts_fitted(theme, backlinks, properties, words, characters, sync, 0.0)
}

/// Below these pane widths the box drops its least useful counts, characters first, so it
/// never runs past the pane it sits in. Sync and backlinks, its two controls, always stay.
const FULL_MIN_ROOM: f32 = 560.0;
const PROPERTIES_MIN_ROOM: f32 = 440.0;
const WORDS_MIN_ROOM: f32 = 320.0;

/// The box for a pane `room` points wide (`0.0` before the first layout shows everything).
pub fn view_counts_fitted(
    theme: &Theme,
    backlinks: usize,
    properties: usize,
    words: usize,
    characters: usize,
    sync: crate::sync::SyncStatus,
    room: f32,
) -> El {
    view_with_badge(
        theme,
        Counts {
            backlinks,
            properties,
            words,
            characters,
        },
        sync,
        room,
        None,
    )
}

/// The note's counts the box shows.
pub struct Counts {
    pub backlinks: usize,
    pub properties: usize,
    pub words: usize,
    pub characters: usize,
}

impl Counts {
    /// The counts of a note as saved, for the reading view.
    pub fn of(note: &LoadedNote, backlinks: usize) -> Self {
        Self {
            backlinks,
            properties: note.document.properties.len(),
            words: note.document.word_count(&note.source),
            characters: note.document.char_count(&note.source),
        }
    }
}

/// The box with Vim's mode badge first, when Vim shows one. The badge always stays: on a narrow
/// pane the counts give way first.
pub fn view_with_badge(
    theme: &Theme,
    counts: Counts,
    sync: crate::sync::SyncStatus,
    room: f32,
    badge: Option<El>,
) -> El {
    let Counts {
        backlinks,
        properties,
        words,
        characters,
    } = counts;
    // The thresholds were measured at 13 px interface text; larger text needs more room.
    let scale = theme.ui_scale().max(1.0);
    let fits = |min: f32| room <= 0.0 || room >= min * scale;
    let mut bar = row()
        .key("status-bar")
        .role("status")
        .label(i18n::t(Msg::DocumentStatistics))
        .pin(None, None, Some(0.0), Some(0.0))
        .h(theme.status_height())
        .pl(4.0)
        .pr(12.0)
        .gap(8.0)
        .items_center()
        .fill(theme.bg_secondary)
        .border_sides([1.0, 0.0, 0.0, 1.0], theme.border)
        .corners([theme::STATUS_RADIUS, 0.0, 0.0, 0.0]);
    if room > 0.0 {
        bar = bar.max_w(room).clip_soft(0.0);
    }
    if let Some(badge) = badge {
        bar = bar.child(badge);
    }
    // An unlinked vault has nothing to report, so the box keeps to the note's counts.
    if sync != crate::sync::SyncStatus::Disconnected {
        bar = bar.child(sync_status(theme, sync)).child(dot(theme));
    }
    bar = bar.child(backlink_count(theme, backlinks));
    if fits(PROPERTIES_MIN_ROOM) {
        bar = bar.child(dot(theme)).child(item(
            theme,
            &counted(properties, Msg::PropertyOne, Msg::PropertyMany),
        ));
    }
    if fits(WORDS_MIN_ROOM) {
        bar = bar
            .child(dot(theme))
            .child(item(theme, &counted(words, Msg::WordOne, Msg::WordMany)));
    }
    if fits(FULL_MIN_ROOM) {
        bar = bar.child(dot(theme)).child(item(
            theme,
            &counted(characters, Msg::CharacterOne, Msg::CharacterMany),
        ));
    }
    bar
}

/// The widest the AI activity pill grows before its text truncates.
const AI_PILL_MAX_WIDTH: f32 = 280.0;

/// What the assistant is doing, in a few words: the folder note, the agent step, or thinking.
fn ai_activity(state: &State) -> String {
    use crate::ai::strings::{self, Label};
    let ui = &state.ai.ui;
    if let Some((current, total, note)) = &ui.folder_progress {
        return strings::folder_progress(*current, *total, note);
    }
    if ui.current_step > 0 && ui.max_steps > 0 {
        return strings::step_progress(ui.current_step, ui.max_steps);
    }
    Label::Thinking.text().to_owned()
}

/// A compact pill over the workspace's bottom-right corner while the assistant works: a chat
/// streaming, an agent stepping or folder flashcards generating. Pressing it opens the panel.
/// It floats just above the status box, clear of the right sidebar.
pub fn ai_busy_pill(theme: &Theme, state: &State) -> Option<El> {
    if !state.ai.ui.is_busy() || state.zen.active {
        return None;
    }
    let label = ai_activity(state);
    let status_shown = state.status_bar_open && state.active_note().is_some();
    let bottom = if status_shown {
        theme.status_height() + 6.0
    } else {
        8.0
    };
    let right = if state.right.open {
        state.right_visible_width() + theme::DIVIDER_WIDTH + 8.0
    } else {
        8.0
    };
    let title = crate::ai::strings::Label::Title.text();
    Some(
        row()
            .key("statusbar:ai-busy")
            .role("button")
            .label(format!("{title}: {label}"))
            .help(title)
            .help_above()
            .focusable(true)
            .press_on_return()
            .pin(None, None, Some(right), Some(bottom))
            .h(theme.status_height() - 2.0)
            .max_w(AI_PILL_MAX_WIDTH)
            .px(9.0)
            .gap(6.0)
            .items_center()
            .radius(theme.status_height())
            .fill(theme.bg_secondary)
            .border(1.0, theme.accent.alpha(0.45))
            .box_shadow(theme.menu_shadow())
            .hover_group_pointer()
            .hover_fill(theme.accent_soft)
            .press_fill(theme.item_active)
            .press_scale(0.97)
            .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_ai_panel(tx))
            .child(rune::icon(&crate::icons::SPARKLE, 12.0).color(theme.accent))
            .child(
                text(label)
                    .font(theme.status())
                    .color(theme.text_muted)
                    .group_color(theme.text_normal)
                    .min_w(0.0)
                    .truncate(),
            ),
    )
}

/// The backlinks count is the box's one control: it opens the right sidebar on them.
fn backlink_count(theme: &Theme, backlinks: usize) -> El {
    let label = counted(backlinks, Msg::BacklinkOne, Msg::BacklinkMany);
    el().key("status-backlinks")
        .role("button")
        .label(label.clone())
        .help(i18n::t(Msg::ShowBacklinks))
        .help_above()
        .focusable(true)
        .press_on_return()
        .h(theme.status_height() - 4.0)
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

/// The vault's sync state: a small dot in the state's color and its short name. Pressing it
/// opens the sync panel.
fn sync_status(theme: &Theme, sync: crate::sync::SyncStatus) -> El {
    use crate::sync::SyncStatus;
    let label = crate::sync::strings::status(sync);
    let ink = match sync {
        SyncStatus::Synced | SyncStatus::Syncing => theme.accent,
        SyncStatus::Ready | SyncStatus::Pending(_) => theme.text_muted,
        SyncStatus::Attention | SyncStatus::Conflict(_) => theme.warning,
        SyncStatus::Error => theme.text_error,
        SyncStatus::Offline | SyncStatus::Disconnected => theme.text_faint,
    };
    row()
        .key("status-sync")
        .role("button")
        .label(label.clone())
        .help(i18n::t(Msg::OpenSyncPanel))
        .help_above()
        .focusable(true)
        .press_on_return()
        .h(theme.status_height() - 4.0)
        .px(5.0)
        .gap(6.0)
        .items_center()
        .radius(4.0)
        .fill(Color::TRANSPARENT)
        .hover_group_pointer()
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_sync_panel(tx))
        .child(el().size(6.0, 6.0).radius(3.0).fill(ink).a11y_hidden())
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

    #[test]
    fn a_linked_vault_shows_its_sync_state_and_opens_the_panel() {
        let mut rt = shell();
        assert!(
            rt.find("status-sync").is_none(),
            "an unlinked vault keeps the box to its counts"
        );
        rt.update(|state, _| state.sync_ui.preview_demo());
        rt.frame(0.0);
        let elements = rt.elements();
        let element = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("status-sync"))
            .expect("the sync state is in the box");
        assert_eq!(element.role, "button");
        assert_eq!(
            element.label.as_deref(),
            Some(crate::sync::strings::status(rt.state.sync_ui.status_summary()).as_str())
        );
        let (status, _) = rt.presented("status-bar").expect("status bar is laid out");
        assert_eq!(status[0] + status[2], 1500.0, "the box stays pinned right");

        click(&mut rt, "status-sync");
        assert!(rt.state.sync_ui.open, "the click opens the sync panel");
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
