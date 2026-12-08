//! The quick switcher and the command palette: one Obsidian-style modal, two lists.
//!
//! The prompt owns the keyboard. Up and Down move a highlight through the results, Return opens
//! the highlighted note or runs the highlighted command, and Escape dismisses. The switcher does
//! not create notes by name yet, so it promises nothing it cannot do; `El::modal` traps focus, makes the shell behind it inert and hands focus
//! back to whatever held it when the palette opened.
//!
//! Results are computed once per query and index revision by [`crate::State::refresh_palette`],
//! then shared by the renderer, the arrow keys and Return, so a keystroke never lists the vault
//! twice.

use core_index::QuickMatch;
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use rune::{
    AutoComplete, Color, El, HasPopup, Key, KeyEvent, Mods, ScrollSpec, Span, TextEdit, Tx, col,
    icon, rich, row, spacer, text, text_input,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::State;
use crate::commands::{self, Command};
use crate::i18n::{Msg, t};
use crate::icons;
use crate::theme::{self, Theme};

/// Which list the modal shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Notes from the link index, fuzzy-matched by `Index::quick_switch`.
    Switcher,
    /// The command registry.
    Commands,
}

impl Mode {
    /// The dialog and listbox name.
    pub fn title(self) -> &'static str {
        match self {
            Self::Switcher => t(Msg::QuickSwitcher),
            Self::Commands => t(Msg::CommandPalette),
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Switcher => t(Msg::SwitcherPlaceholder),
            Self::Commands => t(Msg::CommandsPlaceholder),
        }
    }

    fn footer(self) -> &'static str {
        match self {
            Self::Switcher => t(Msg::SwitcherFooter),
            Self::Commands => t(Msg::CommandsFooter),
        }
    }

    fn empty(self) -> &'static str {
        match self {
            Self::Switcher => t(Msg::NoNotesFound),
            Self::Commands => t(Msg::NoCommandsFound),
        }
    }
}

/// How many candidates the list holds; the modal scrolls past ten rows.
pub const SWITCHER_LIMIT: usize = 50;

/// The palette's commands, listed by the palette itself.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            core_config::commands::QUICK_SWITCHER,
            "Open quick switcher",
            |state, _| state.open_palette(Mode::Switcher),
        ),
        Command::new(
            core_config::commands::COMMAND_PALETTE,
            "Open command palette",
            |state, _| state.open_palette(Mode::Commands),
        ),
    ]
}

/// One row: a note from the switcher or a command id.
pub enum Entry {
    Note(QuickMatch),
    Command(&'static str),
}

impl Entry {
    pub fn key(&self) -> String {
        match self {
            Self::Note(note) => format!("palette-note:{}", note.path.as_str()),
            Self::Command(id) => format!("palette-command:{id}"),
        }
    }
}

/// The palette's model: whether it is open, what the prompt says, which row is highlighted, the
/// cached results and which commands the palette picked last.
#[derive(Default)]
pub struct Palette {
    pub mode: Option<Mode>,
    pub query: TextEdit,
    pub selected: usize,
    /// Command ids, most recently picked first.
    pub recent: Vec<&'static str>,
    entries: Vec<Entry>,
    cache: Option<CacheKey>,
    #[cfg(test)]
    refreshes: usize,
}

#[derive(PartialEq, Eq)]
struct CacheKey {
    mode: Mode,
    query: String,
    revision: u64,
}

impl Palette {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.mode.is_some()
    }

    /// Shows the palette on `mode` with an empty prompt and the first row highlighted. The caller
    /// refreshes the results; use [`crate::State::open_palette`].
    pub fn open(&mut self, mode: Mode) {
        self.mode = Some(mode);
        self.query = TextEdit::new("");
        self.selected = 0;
        self.entries.clear();
        self.cache = None;
    }

    pub fn close(&mut self) {
        self.mode = None;
    }

    /// Moves a command to the front of the recent list and invalidates the command order.
    pub fn record(&mut self, id: &'static str) {
        self.recent.retain(|seen| *seen != id);
        self.recent.insert(0, id);
        self.cache = None;
    }

    /// The rows shared by the renderer, navigation and Return.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Whether the cached rows were computed for this mode, query and vault revision.
    pub fn is_cached(&self, mode: Mode, query: &str, revision: u64) -> bool {
        self.cache
            .as_ref()
            .is_some_and(|key| key.mode == mode && key.query == query && key.revision == revision)
    }

    pub fn store(&mut self, mode: Mode, query: String, revision: u64, entries: Vec<Entry>) {
        self.entries = entries;
        self.cache = Some(CacheKey {
            mode,
            query,
            revision,
        });
        #[cfg(test)]
        {
            self.refreshes += 1;
        }
    }

    /// How many times results were computed, for the caching tests.
    #[cfg(test)]
    pub fn refreshes(&self) -> usize {
        self.refreshes
    }
}

pub fn view(theme: &Theme, state: &State) -> El {
    let mode = state.palette.mode.unwrap_or(Mode::Switcher);
    let query = state.palette.query.text.as_str();
    debug_assert!(
        state.palette.is_cached(mode, query, state.revision()),
        "every palette mutation refreshes the cache before the next view"
    );
    let entries = state.palette.entries();
    let selected = state.palette.selected.min(entries.len().saturating_sub(1));
    let active = entries.get(selected).map(Entry::key).unwrap_or_default();

    let field = text_input(&state.palette.query, theme.palette_input())
        .key("palette-input")
        .role("combobox")
        .label(mode.title())
        .single_line()
        .autofocus()
        .expanded(true)
        .grow(1.0)
        .min_w(0.0)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .placeholder(mode.placeholder(), theme.text_faint)
        .has_popup(HasPopup::Listbox)
        .controls("palette-results")
        .auto_complete(AutoComplete::List)
        .active_descendant(active)
        .on_edit(|state: &mut State| &mut state.palette.query)
        .on_input_change(|state: &mut State, tx: &mut Tx| {
            state.palette.selected = 0;
            state.refresh_palette();
            tx.scroll_to_instant("palette-results", 0.0, 0.0);
        })
        .on_input_key(input_key);

    let input_row = row()
        .key("palette-input-row")
        .h(theme::PALETTE_INPUT_HEIGHT)
        .w_full()
        .px(18.0)
        .gap(12.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            icon(
                match mode {
                    Mode::Switcher => &icons::SEARCH,
                    Mode::Commands => &icons::TERMINAL,
                },
                theme::ICON_SIZE + 2.0,
            )
            .color(theme.text_faint)
            .a11y_hidden(),
        )
        .child(field);

    let mut results = col()
        .key("palette-results")
        .role("listbox")
        .label(mode.title())
        .w_full()
        .px(theme::PALETTE_LIST_INSET)
        .max_h(theme::PALETTE_ROW_HEIGHT * theme::PALETTE_MAX_ROWS as f32)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (index, entry) in entries.iter().enumerate() {
        results = results.child(result_row(theme, state, entry, index == selected));
    }
    if entries.is_empty() {
        results = results.child(
            text(mode.empty())
                .key("palette-empty")
                .font(theme.palette_row())
                .color(theme.text_faint)
                .h(theme::PALETTE_ROW_HEIGHT)
                .px(12.0)
                .center_y(),
        );
    }
    let list = col().w_full().py(theme::PALETTE_LIST_INSET).child(results);

    let footer = row()
        .key("palette-footer")
        .h(theme::PALETTE_FOOTER_HEIGHT)
        .w_full()
        .px(16.0)
        .gap(16.0)
        .items_center()
        .fill(theme.bg_secondary.alpha(0.6))
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
        .children(footer_hints(theme, mode));

    let panel = col()
        .key("palette-modal")
        .role("dialog")
        .label(mode.title())
        .modal(true, |state: &mut State| state.dismiss_palette())
        .w(theme::palette_width(state.window_width))
        .radius(theme::PALETTE_RADIUS)
        .clip_rounded(theme::PALETTE_RADIUS)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.modal_shadow())
        .child(input_row)
        .child(list)
        .child(footer);

    crate::motion::popover(
        col()
            .key("palette-backdrop")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(theme.scrim())
            .items_center()
            .pt(theme::palette_top(state.window_height()))
            .child(panel),
        state,
    )
}

/// The footer's instructions as keycaps and their action, from the localized footer line. Each
/// hint is separated by three spaces; its first word names the keys.
fn footer_hints(theme: &Theme, mode: Mode) -> Vec<El> {
    mode.footer()
        .split("   ")
        .filter_map(|hint| {
            let (keys, action) = hint.trim().split_once(' ')?;
            let mut item = row().gap(6.0).items_center();
            for key in footer_keys(keys) {
                item = item.child(theme.keycap(key));
            }
            Some(
                item.child(
                    text(action.to_owned())
                        .font(theme.palette_footer())
                        .color(theme.text_faint)
                        .nowrap(),
                ),
            )
        })
        .collect()
}

/// Splits a footer key group such as `↑↓` or `⇧↵` into one cap per key. `esc` stays whole.
fn footer_keys(keys: &str) -> Vec<String> {
    if keys.chars().all(|c| c.is_ascii_alphabetic()) {
        return vec![keys.to_owned()];
    }
    keys.chars().map(String::from).collect()
}

fn result_row(theme: &Theme, state: &State, entry: &Entry, selected: bool) -> El {
    let query = state.palette.query.text.as_str();
    let name = match entry {
        Entry::Note(note) => note.title.as_str(),
        Entry::Command(id) => state.command(id).map_or(*id, |command| command.title()),
    };
    let spans = highlight_spans(
        name,
        query,
        if theme.dark {
            theme.accent.mix(Color::WHITE, 0.25)
        } else {
            theme.accent
        },
    );
    let title = match entry {
        Entry::Note(note) => {
            let mut value = note.title.clone();
            let mut spans = spans;
            if let Some(folder) = parent_folder(note.path.as_str()) {
                let start = value.len() + 2;
                value.push_str("  ");
                value.push_str(&folder);
                spans.push(
                    Span::new(start, value.len())
                        .size(theme.palette_meta().size)
                        .color(theme.text_faint),
                );
            }
            rich(value, spans)
        }
        Entry::Command(_) => rich(name.to_owned(), spans),
    };

    let mut content = row()
        .w_full()
        .h_full()
        .min_w(0.0)
        .items_center()
        .gap(4.0)
        .child(
            title
                .font(theme.palette_row())
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if let Entry::Command(id) = entry {
        let caps = commands::hotkey(state, id);
        if !caps.is_empty() {
            content = content.child(spacer());
            for cap in caps {
                content = content.child(theme.keycap(cap));
            }
        }
    }

    let mut row = row()
        .key(entry.key())
        .role("option")
        .label(name.to_owned())
        .focus_selected(selected)
        .w_full()
        .h(theme::PALETTE_ROW_HEIGHT)
        .px(12.0)
        .radius(theme::PALETTE_ROW_RADIUS)
        .fill(if selected {
            theme.item_active
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if selected {
            theme.item_active
        } else {
            theme.item_hover
        })
        .items_center();
    // The selected row is its pill, as in the other lists; no accent bar.
    row = row.child(content);
    match entry {
        Entry::Note(note) => {
            let path = note.path.as_str().to_owned();
            row = row.on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.palette.close();
                state.open_path_and_focus(&path, false, tx);
            });
        }
        Entry::Command(id) => {
            let id = *id;
            row = row.on_press_tx(move |state: &mut State, tx: &mut Tx| {
                commands::run_from_palette(state, id, tx);
            });
        }
    }
    row
}

/// The folder a note sits in, as the quick switcher shows it after the title.
fn parent_folder(path: &str) -> Option<String> {
    path.rsplit_once('/').map(|(folder, _)| folder.to_owned())
}

/// The letter of a plain Ctrl chord: `Key::Command` off macOS, text with `ctrl` on it.
fn ctrl_letter(event: &KeyEvent) -> Option<char> {
    let mods = event.mods;
    if !mods.ctrl || mods.alt || mods.shift {
        return None;
    }
    match &event.key {
        Key::Command(character) => Some(character.to_ascii_lowercase()),
        Key::Text(text) if text.chars().count() == 1 => {
            text.chars().next().map(|c| c.to_ascii_lowercase())
        }
        _ => None,
    }
}

/// Whether `event` begins a hotkey: Ctrl is the primary modifier off macOS, so Ctrl+P and
/// Ctrl+K are `Mod+P` and the start of `Mod+K` sequences there, and those keep running.
fn starts_hotkey(state: &State, event: &KeyEvent) -> bool {
    let Some(pressed) =
        crate::binding_chord(event).and_then(|chord| core_config::KeySequence::new(vec![chord]))
    else {
        return false;
    };
    let platform = state.hotkeys.platform();
    state.hotkeys.bindings().iter().any(|(_, sequences)| {
        sequences
            .iter()
            .any(|sequence| sequence.starts_with(&pressed, platform))
    })
}

fn input_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    // Ctrl+J/Ctrl+N and Ctrl+K/Ctrl+P walk the list as in Vim, Emacs and most pickers, so the
    // hands stay on the home row. With Vim on they always do; with it off, a chord a hotkey
    // owns (Ctrl is `Mod` off macOS: `Mod+P`, `Mod+N`, `Mod+K …`) keeps running its command.
    let picker = state.settings.config.vim.enabled || !starts_hotkey(state, event);
    match ctrl_letter(event).filter(|_| picker) {
        Some('j' | 'n') => return move_selection(state, 1, tx),
        Some('k' | 'p') => return move_selection(state, -1, tx),
        _ => {}
    }
    match event.key {
        Key::Down => move_selection(state, 1, tx),
        Key::Up => move_selection(state, -1, tx),
        Key::Enter => {
            activate(state, event.mods, tx);
            true
        }
        _ => false,
    }
}

fn move_selection(state: &mut State, delta: isize, tx: &mut Tx) -> bool {
    let len = state.palette.entries().len();
    if len == 0 {
        state.palette.selected = 0;
        return true;
    }
    let current = state.palette.selected.min(len - 1);
    let next = (current as isize + delta).rem_euclid(len as isize) as usize;
    let key = state.palette.entries()[next].key();
    state.palette.selected = next;
    tx.scroll_into_view_in("palette-results", key);
    true
}

fn activate(state: &mut State, mods: Mods, tx: &mut Tx) {
    let len = state.palette.entries().len();
    if len == 0 {
        // Nothing to open: a switcher query that matches no note stays in the prompt to be
        // corrected, and an empty command list closes as before.
        if state.palette.mode != Some(Mode::Switcher) || state.palette.query.text.trim().is_empty()
        {
            state.palette.close();
        }
        return;
    }
    let index = state.palette.selected.min(len - 1);
    let pick = match &state.palette.entries()[index] {
        Entry::Note(note) => Pick::Note(note.path.as_str().to_owned()),
        Entry::Command(id) => Pick::Command(id),
    };
    state.palette.close();
    match pick {
        Pick::Note(path) => state.open_path_and_focus(&path, mods.cmd, tx),
        Pick::Command(id) => commands::run_from_palette(state, id, tx),
    }
}

enum Pick {
    Note(String),
    Command(&'static str),
}

/// Byte ranges of `value` the query matched, from nucleo's own alignment, so the highlight is the
/// same match the scorer ranked. It runs over the title only: a token that matches the path or an
/// alias highlights nothing here.
fn highlight_spans(value: &str, query: &str, color: Color) -> Vec<Span> {
    if value.is_empty() || query.trim().is_empty() {
        return Vec::new();
    }
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut bases = Vec::new();
    let haystack = if value.is_ascii() {
        Utf32Str::Ascii(value.as_bytes())
    } else {
        // One entry per grapheme, as `Utf32Str::new` builds it. Building it here keeps a
        // decomposed accent (`Cafe\u{301}`) on the grapheme path: nucleo's own constructor takes
        // its ASCII shortcut when every grapheme starts with an ASCII character, and then
        // reports byte indices for a string that still holds the mark's bytes.
        bases.extend(
            value
                .graphemes(true)
                .map(|grapheme| grapheme.chars().next().expect("a grapheme is not empty")),
        );
        Utf32Str::Unicode(&bases)
    };
    let mut indices = Vec::new();
    let matched = pattern.indices(haystack, &mut matcher, &mut indices);
    if matched.is_none() {
        return Vec::new();
    }
    indices.sort_unstable();
    indices.dedup();

    // Nucleo reports grapheme indices (its matcher segments by grapheme); spans are UTF-8 byte
    // ranges. A decomposed accent belongs to its base grapheme and highlights with it.
    let mut spans = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    let mut wanted = indices.iter().copied().peekable();
    for (position, (offset, grapheme)) in value.grapheme_indices(true).enumerate() {
        let hit = wanted.peek() == Some(&(position as u32));
        if hit {
            wanted.next();
        }
        let end = offset + grapheme.len();
        if hit {
            run = Some(run.map_or((offset, end), |(start, _)| (start, end)));
        } else if let Some((start, end)) = run.take() {
            spans.push(Span::new(start, end).weight(600.0).color(color));
        }
    }
    if let Some((start, end)) = run {
        spans.push(Span::new(start, end).weight(600.0).color(color));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(value: &str, query: &str) -> Vec<(usize, usize)> {
        highlight_spans(value, query, Color::WHITE)
            .iter()
            .map(|span| (span.start as usize, span.end as usize))
            .collect()
    }

    #[test]
    fn highlighting_follows_nucleo_for_ascii_titles() {
        assert_eq!(ranges("Markdown kitchen", "kit"), [(9, 12)]);
        assert_eq!(ranges("Quick switcher", "q sw"), [(0, 1), (6, 8)]);
    }

    #[test]
    fn highlighting_covers_the_accented_grapheme_as_bytes() {
        assert_eq!(ranges("Café", "cafe"), [(0, 5)]);
        let decomposed = ranges("Cafe\u{301}", "cafe");
        assert_eq!(
            decomposed,
            [(0, 6)],
            "the combining mark highlights with its base"
        );
        assert!(
            decomposed
                .iter()
                .all(|&(start, end)| "Cafe\u{301}".is_char_boundary(start)
                    && "Cafe\u{301}".is_char_boundary(end)),
            "spans start and end on character boundaries"
        );
    }

    #[test]
    fn a_decomposed_accent_shifts_grapheme_indices_into_the_right_bytes() {
        let value = "Cafe\u{301} Noir";
        assert_eq!(
            ranges(value, "noir"),
            [(7, 11)],
            "Noir, not the space before it"
        );
        assert_eq!(
            &value[7..11],
            "Noir",
            "the range covers exactly the matched graphemes"
        );
    }

    #[test]
    fn highlighting_handles_out_of_order_tokens() {
        assert_eq!(
            ranges("Local LLMs make note-taking private again", "priv llm"),
            [(6, 9), (28, 32)]
        );
        assert_eq!(ranges("Local LLMs", "zzz"), []);
    }

    #[test]
    fn highlighted_characters_are_bold_in_the_accent() {
        let spans = highlight_spans("Values", "val", Color::WHITE);
        assert!(spans.iter().all(|span| span.weight == Some(600.0)));
        assert!(spans.iter().all(|span| span.color == Some(Color::WHITE)));
    }

    #[test]
    fn a_note_row_shows_its_folder_after_the_title() {
        assert_eq!(parent_folder("Pitches/LLMs.md").as_deref(), Some("Pitches"));
        assert_eq!(parent_folder("Welcome.md"), None);
    }

    #[test]
    fn recording_a_command_moves_it_to_the_front_once() {
        let mut palette = Palette::new();
        palette.record("switcher:open");
        palette.record("app:toggle-left-sidebar");
        palette.record("switcher:open");
        assert_eq!(palette.recent, ["switcher:open", "app:toggle-left-sidebar"]);
    }
}
