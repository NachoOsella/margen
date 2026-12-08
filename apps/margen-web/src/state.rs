use std::{
    cell::RefCell,
    collections::{BTreeSet, VecDeque},
    rc::Rc,
};

use core_github::{PairingPayload, Repo, Token};
use core_review::Rating;
use core_vault::VaultPath;
use core_web::WebCardPrompt;
use rune::{Key, KeyEvent, TextEdit, Tx};

use crate::{
    engine::{Action, Command, Issue, SyncStatus, Vault, WebEvent},
    explorer::FileRows,
    oauth::{AuthUi, SwitchIntent},
    render_md::ReaderDocument,
};

/// A heading a link asked to show once the target note's view is mounted.
pub(crate) struct HeadingReveal {
    path: VaultPath,
    key: String,
}

/// The parsed note the reader last rendered, kept across commits until the vault's content
/// revision changes.
pub(crate) struct NoteMarkdown {
    path: VaultPath,
    revision: u64,
    document: Rc<ReaderDocument>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Pane {
    #[default]
    Files,
    Note,
    Search,
    Study,
}

#[derive(Default)]
pub(crate) enum Study {
    #[default]
    Hub,
    Session {
        remaining: VecDeque<WebCardPrompt>,
        total: usize,
        revealed: bool,
        reviewed: usize,
    },
    Done(usize),
}

/// One note being edited. The source is split into contiguous chunks, each with its own field, so
/// a field only lays out the text it shows: a phone re-lays out a whole `TextEdit` on every
/// keystroke and on entry. `edit` is the first chunk; a note under one chunk's limits is that
/// one chunk and behaves exactly like a single-field editor.
pub(crate) struct Draft {
    pub base: String,
    pub edit: TextEdit,
    /// Chunks after the first, in source order.
    rest: Vec<TextEdit>,
    /// Source offset each chunk starts at; `starts.len() == 1 + rest.len()`.
    starts: Vec<usize>,
    /// Mean chunk height in points, for the editor's virtual rows.
    row_estimate: f32,
}

/// The most one editor field holds before the next chunk starts. Layout, not bytes, is what a
/// commit pays for: at 6x CPU throttle on a 390x844 viewport a field costs about 0.3 ms per
/// line per keystroke and per mount, so 120 lines keep both under a frame. The byte cap stops a
/// note of very long lines from shaping one huge line per chunk.
const EDITOR_CHUNK_LINES: usize = 120;
const EDITOR_CHUNK_BYTES: usize = 6 * 1024;

/// The editor's line height in points, for the virtual rows' height estimate.
const EDITOR_LINE_HEIGHT: f32 = 24.0;

impl Draft {
    pub(crate) fn new(base: &str) -> Self {
        let starts = chunk_starts(base);
        let chunks: Vec<TextEdit> = starts
            .iter()
            .enumerate()
            .map(|(i, &start)| {
                let end = starts.get(i + 1).copied().unwrap_or(base.len());
                TextEdit::new(&base[start..end])
            })
            .collect();
        let lines = chunks
            .iter()
            .map(|chunk| chunk.text.lines().count())
            .sum::<usize>();
        let row_estimate = (lines as f32 / chunks.len() as f32) * EDITOR_LINE_HEIGHT;
        let mut chunks = chunks.into_iter();
        let edit = chunks.next().expect("a draft holds at least one chunk");
        Self {
            base: base.to_owned(),
            edit,
            rest: chunks.collect(),
            starts,
            row_estimate: row_estimate.max(EDITOR_LINE_HEIGHT),
        }
    }

    pub(crate) fn chunks(&self) -> usize {
        1 + self.rest.len()
    }

    pub(crate) fn chunk(&self, i: usize) -> &TextEdit {
        match i {
            0 => &self.edit,
            _ => &self.rest[i - 1],
        }
    }

    pub(crate) fn chunk_mut(&mut self, i: usize) -> &mut TextEdit {
        match i {
            0 => &mut self.edit,
            _ => &mut self.rest[i - 1],
        }
    }

    /// The whole source as the fields hold it now.
    pub(crate) fn text(&self) -> String {
        if self.rest.is_empty() {
            return self.edit.text.clone();
        }
        let mut out = String::with_capacity(self.base.len() + 64);
        out.push_str(&self.edit.text);
        for chunk in &self.rest {
            out.push_str(&chunk.text);
        }
        out
    }

    /// Whether any field differs from the source the draft started from.
    pub(crate) fn changed(&self) -> bool {
        (0..self.chunks()).any(|i| {
            let start = self.starts[i];
            let end = self.starts.get(i + 1).copied().unwrap_or(self.base.len());
            self.chunk(i).text != self.base[start..end]
        })
    }

    pub(crate) fn words(&self) -> usize {
        let mut count = 0;
        let mut in_word = false;
        for i in 0..self.chunks() {
            let text = &self.chunk(i).text;
            if text.is_empty() {
                continue;
            }
            count += text.split_whitespace().count();
            if in_word && text.starts_with(|ch: char| !ch.is_whitespace()) {
                count -= 1;
            }
            in_word = text.ends_with(|ch: char| !ch.is_whitespace());
        }
        count
    }

    pub(crate) fn row_estimate(&self) -> f32 {
        self.row_estimate
    }
}

/// Where the editor starts each of its fields: at a blank line once a chunk reaches its line or
/// byte target, never inside a fenced code block, and at a newline when one block alone is longer
/// than a chunk.
fn chunk_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0];
    let mut line_start = 0;
    let mut chunk_start = 0;
    let mut chunk_lines = 0;
    let mut fenced = false;
    while line_start < source.len() {
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |i| line_start + i);
        let line = &source[line_start..line_end];
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        }
        let next = (line_end + 1).min(source.len());
        chunk_lines += 1;
        if !fenced
            && line.trim().is_empty()
            && (chunk_lines >= EDITOR_CHUNK_LINES || next - chunk_start >= EDITOR_CHUNK_BYTES)
            && next < source.len()
        {
            starts.push(next);
            chunk_start = next;
            chunk_lines = 0;
        }
        line_start = next;
    }
    // A huge code block, table or wrapped line still has to fit a field. Inspect at most two
    // chunks at a time, preferring a newline without exceeding the byte or line cap.
    let mut bounded = Vec::with_capacity(starts.len());
    for (mut start, end) in starts.iter().copied().zip(
        starts
            .iter()
            .copied()
            .skip(1)
            .chain(std::iter::once(source.len())),
    ) {
        bounded.push(start);
        loop {
            let mut limit = end.min(start + EDITOR_CHUNK_BYTES * 2);
            while !source.is_char_boundary(limit) {
                limit -= 1;
            }
            let prefix = &source[start..limit];
            let cut = if prefix.lines().count() > EDITOR_CHUNK_LINES * 2 {
                start
                    + prefix
                        .match_indices('\n')
                        .nth(EDITOR_CHUNK_LINES - 1)
                        .unwrap()
                        .0
                    + 1
            } else if limit < end {
                start + prefix.rfind('\n').map_or(prefix.len(), |index| index + 1)
            } else {
                break;
            };
            bounded.push(cut);
            start = cut;
        }
    }
    bounded
}

pub struct WebAppState {
    pub(crate) spanish: bool,
    pub(crate) light: bool,
    pub(crate) narrow: bool,
    pub(crate) connecting: bool,
    pub(crate) connected: bool,
    pub(crate) syncing: bool,
    pub(crate) offline: bool,
    /// The OAuth cookie expired. Unlike signing out, this keeps every cached note and review.
    pub(crate) expired: bool,
    pub(crate) auth: AuthUi,
    /// A switch the user asked for while work was queued, waiting on "Sync first" or "Cancel".
    pub(crate) switch_guard: Option<SwitchIntent>,
    pub(crate) local_action: Option<Action>,
    pub(crate) issue: Option<Issue>,
    pub(crate) gpu_fallback: bool,
    pub(crate) repo: TextEdit,
    pub(crate) branch: TextEdit,
    pub(crate) token: TextEdit,
    pub(crate) vault: Vault,
    pub(crate) sync_status: SyncStatus,
    pub(crate) pane: Pane,
    pub(crate) note: Option<VaultPath>,
    pub(crate) draft: Option<Draft>,
    pub(crate) query: TextEdit,
    pub(crate) collapsed: BTreeSet<VaultPath>,
    pub(crate) study: Study,
    pub(crate) conflicts_open: bool,
    pub(crate) menu_open: bool,
    pub(crate) pending_reveal: Option<HeadingReveal>,
    pub(crate) markdown: RefCell<Option<NoteMarkdown>>,
    pub(crate) file_rows: RefCell<Option<FileRows>>,
    #[cfg(target_arch = "wasm32")]
    pub(crate) handle: Option<rune::AppHandle<Self>>,
    #[cfg(target_arch = "wasm32")]
    pub(crate) next_poll: f64,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) preview: core_web::WebVaultStore<core_web::MemoryCache>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) service: crate::engine::preview::PreviewService,
}

impl Default for WebAppState {
    fn default() -> Self {
        Self {
            spanish: false,
            light: false,
            narrow: true,
            connecting: false,
            connected: false,
            syncing: false,
            offline: false,
            expired: false,
            auth: AuthUi::default(),
            switch_guard: None,
            local_action: None,
            issue: None,
            gpu_fallback: false,
            repo: TextEdit::default(),
            branch: TextEdit::new("main"),
            token: TextEdit::default().secure(),
            vault: Vault::default(),
            sync_status: SyncStatus::default(),
            pane: Pane::Files,
            note: None,
            draft: None,
            query: TextEdit::default(),
            collapsed: BTreeSet::new(),
            study: Study::Hub,
            conflicts_open: false,
            menu_open: false,
            pending_reveal: None,
            markdown: RefCell::new(None),
            file_rows: RefCell::new(None),
            #[cfg(target_arch = "wasm32")]
            handle: None,
            #[cfg(target_arch = "wasm32")]
            next_poll: 0.0,
            #[cfg(not(target_arch = "wasm32"))]
            preview: core_web::WebVaultStore::new(core_web::MemoryCache::new()),
            #[cfg(not(target_arch = "wasm32"))]
            service: Default::default(),
        }
    }
}

impl WebAppState {
    pub(crate) fn dispatch(&mut self, command: Command, tx: &mut Tx) {
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = &self.handle {
            tx.instant();
            crate::browser::dispatch(command, handle.clone());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            use crate::engine::{execute, preview::ready};
            let now = if self.connected {
                crate::demo_now()
            } else {
                core_web::clock::now_utc()
            };
            let event = ready(execute(
                &mut self.preview,
                command,
                &self.service,
                now,
                self.vault.today.map(|date| (date, self.vault.revision)),
            ));
            self.apply_web_event(event, tx);
        }
    }

    pub(crate) fn apply_web_event(&mut self, event: WebEvent, tx: &mut Tx) {
        let WebEvent {
            action,
            result,
            vault,
            status,
            connected,
            auth,
        } = event;
        self.sync_status = status;
        if self.sync_status.pending == 0 {
            self.switch_guard = None;
        }
        if self.sync_status.conflicts.is_empty() {
            self.conflicts_open = false;
        }
        if let Some(vault) = vault {
            self.vault = vault;
            if self.draft.is_none()
                && self
                    .note
                    .as_ref()
                    .is_some_and(|path| self.vault.note(path).is_none())
            {
                self.note = None;
            }
        }
        match action {
            Action::Session => {
                self.connecting = false;
                self.connected = connected;
                self.offline = result == Err(Issue::Offline);
            }
            Action::Sync => {
                self.syncing = false;
                self.offline = result == Err(Issue::Offline);
            }
            Action::Auth => {
                self.auth.busy = None;
                self.local_action = None;
            }
            _ => self.local_action = None,
        }
        if matches!(action, Action::Sync | Action::Session) {
            // Expiry is never a sign-out: the vault stays connected and its queue stays put.
            self.expired = connected && result == Err(Issue::SessionExpired);
            if result.is_ok() && connected {
                self.auth.choosing = false;
                self.auth.review = false;
            }
        }
        match (action, result) {
            (Action::SignOut, Ok(())) => {
                let (spanish, light, narrow, gpu_fallback) =
                    (self.spanish, self.light, self.narrow, self.gpu_fallback);
                let service = self.auth.service;
                #[cfg(not(target_arch = "wasm32"))]
                let fake = std::mem::take(&mut self.service);
                #[cfg(target_arch = "wasm32")]
                let handle = self.handle.take();
                #[cfg(not(target_arch = "wasm32"))]
                let preview = std::mem::replace(
                    &mut self.preview,
                    core_web::WebVaultStore::new(core_web::MemoryCache::new()),
                );
                *self = Self {
                    spanish,
                    light,
                    narrow,
                    gpu_fallback,
                    #[cfg(not(target_arch = "wasm32"))]
                    preview,
                    #[cfg(target_arch = "wasm32")]
                    handle,
                    #[cfg(not(target_arch = "wasm32"))]
                    service: fake,
                    ..Self::default()
                };
                self.auth.service = service;
            }
            (Action::Save, Ok(())) => {
                self.draft = None;
                self.issue = None;
                tx.scroll_to_instant("note-body", 0.0, 0.0);
            }
            (Action::Review, Ok(())) => {
                self.issue = None;
                self.advance(true, tx);
            }
            (Action::Resolve, Ok(())) => self.issue = None,
            (Action::SignOut, Err(Issue::PendingSignOut)) => {
                self.issue = Some(Issue::PendingSignOut);
                if self.menu_open {
                    tx.focus_when_shown("menu-sync", false);
                }
            }
            (Action::Sync | Action::Session, Err(Issue::Offline | Issue::SessionExpired))
                if connected => {}
            (_, Err(Issue::SessionExpired)) => {
                // Not connected: the picker needs a fresh sign-in, which keeps any cache.
                self.auth.user = None;
                self.auth.review = false;
                self.issue = Some(Issue::SessionExpired);
            }
            (_, Err(issue)) => self.issue = Some(issue),
            (Action::Auth, Ok(())) => {
                if matches!(self.issue, Some(Issue::Offline | Issue::RepoName)) {
                    self.issue = None;
                }
            }
            (Action::Sync | Action::Session, Ok(())) => {
                if matches!(
                    self.issue,
                    Some(Issue::Offline | Issue::Sync | Issue::Denied | Issue::SessionExpired)
                ) || (matches!(
                    self.issue,
                    Some(Issue::PendingSignOut | Issue::TargetPending)
                ) && self.sync_status.pending == 0)
                {
                    self.issue = None;
                }
            }
        }
        if let Some(update) = auth {
            self.apply_auth(update, tx);
        }
        tx.instant();
    }

    pub(crate) fn connect(&mut self, tx: &mut Tx) {
        if self.connecting || self.connected {
            return;
        }
        let branch = self.branch.text.trim();
        let token = self.token.text.trim();
        if self.repo.text.trim().is_empty() || branch.is_empty() || token.is_empty() {
            self.issue = Some(Issue::Fields);
            return;
        }
        let Ok(repo) = Repo::parse(self.repo.text.trim()) else {
            self.issue = Some(Issue::Coordinates);
            return;
        };
        let pair = PairingPayload {
            repo,
            branch: branch.to_owned(),
            token: Token::new(token),
        };
        self.token.clear();
        self.issue = None;
        self.connecting = true;
        self.dispatch(Command::Connect(pair), tx);
    }

    pub(crate) fn sync(&mut self, tx: &mut Tx) {
        if !self.connected || self.syncing || self.local_action == Some(Action::SignOut) {
            return;
        }
        self.syncing = true;
        self.dispatch(Command::Sync, tx);
    }

    /// Signs this browser out. `revoke_github` also revokes Margen's grant on GitHub; both
    /// keep the pending-changes gate before the cache is cleared.
    pub(crate) fn sign_out(&mut self, discard_pending: bool, revoke_github: bool, tx: &mut Tx) {
        if self.local_action.is_some() || self.draft.is_some() {
            return;
        }
        self.switch_guard = None;
        self.local_action = Some(Action::SignOut);
        self.dispatch(
            Command::SignOut {
                discard_pending,
                revoke_github,
            },
            tx,
        );
    }

    pub(crate) fn open(&mut self, path: VaultPath, tx: &mut Tx) {
        self.open_at(path, None, tx);
    }

    pub(crate) fn open_at(&mut self, path: VaultPath, heading: Option<&str>, tx: &mut Tx) {
        // Navigation never silently drops a draft, including when a recent sync changed the note.
        let current = self.note.as_ref() == Some(&path);
        if self.draft.is_some() && !current {
            return;
        }
        let Some(source) = self.vault.note(&path) else {
            return;
        };
        let target =
            heading.map(|heading| self.note_markdown(&path, source).heading_target(heading));
        let same_reader = current && self.pane == Pane::Note && !self.conflicts_open;
        self.note = Some(path.clone());
        self.pane = Pane::Note;
        self.conflicts_open = false;
        self.pending_reveal = None;
        match target {
            Some(key) if same_reader => tx.scroll_into_view_in("note-body", key),
            // Wait for layout to know the new reader's virtual rows.
            Some(key) => self.pending_reveal = Some(HeadingReveal { path, key }),
            None => tx.scroll_to_instant("note-body", 0.0, 0.0),
        }
    }

    pub(crate) fn has_heading_reveal(&self, path: &VaultPath) -> bool {
        self.pending_reveal
            .as_ref()
            .is_some_and(|reveal| reveal.path == *path)
    }

    pub(crate) fn take_heading_reveal(&mut self, path: &VaultPath) -> Option<String> {
        if !self.has_heading_reveal(path) {
            return None;
        }
        self.pending_reveal.take().map(|reveal| reveal.key)
    }

    /// The parsed note, sharing the last parse while the note's source is unchanged.
    pub(crate) fn note_markdown(&self, path: &VaultPath, source: &str) -> Rc<ReaderDocument> {
        let mut slot = self.markdown.borrow_mut();
        if let Some(cache) = slot.as_ref()
            && cache.path == *path
            && cache.revision == self.vault.revision
        {
            return Rc::clone(&cache.document);
        }
        let document = Rc::new(ReaderDocument::new(source));
        *slot = Some(NoteMarkdown {
            path: path.clone(),
            revision: self.vault.revision,
            document: Rc::clone(&document),
        });
        document
    }

    pub(crate) fn edit(&mut self, tx: &mut Tx) {
        if self.local_action == Some(Action::SignOut) {
            return;
        }
        if let Some(base) = self.note.as_ref().and_then(|path| self.vault.note(path)) {
            let draft = Draft::new(base);
            // A long note opens at its end, where appending a line is the common edit, with the
            // caret on screen. The first chunk keeps the `editor` key a short note already had.
            if draft.chunks() > 1 {
                // The last chunk holds the end of the note, where the caret starts: scroll it in so
                // the field is built, then let the field reveal the caret itself.
                tx.scroll_to_bottom_instant("editor-body");
                tx.focus_when_shown(format!("editor-chunk-{}", draft.chunks() - 1), false);
            } else {
                tx.focus_when_shown("editor", false);
            }
            self.draft = Some(draft);
        }
    }

    pub(crate) fn save(&mut self, tx: &mut Tx) {
        if self.local_action.is_some() {
            return;
        }
        let (Some(path), Some(draft)) = (&self.note, &self.draft) else {
            return;
        };
        let command = Command::Save {
            path: path.clone(),
            base: draft.base.clone(),
            draft: draft.text(),
        };
        self.local_action = Some(Action::Save);
        self.dispatch(command, tx);
    }

    pub(crate) fn cancel_edit(&mut self) {
        if self.local_action != Some(Action::Save) {
            self.draft = None;
            if matches!(self.issue, Some(Issue::Changed | Issue::Cache)) {
                self.issue = None;
            }
        }
    }

    /// Starts a session over today's queue, or only `deck`'s cards when one is given.
    pub(crate) fn start_review(&mut self, deck: Option<&str>, tx: &mut Tx) {
        let remaining: VecDeque<_> = self
            .vault
            .queue
            .due
            .iter()
            .chain(&self.vault.queue.new)
            .filter(|card| deck.is_none_or(|deck| card.deck == deck))
            .cloned()
            .collect();
        if !remaining.is_empty() {
            self.study = Study::Session {
                total: remaining.len(),
                remaining,
                revealed: false,
                reviewed: 0,
            };
            tx.scroll_to_instant("study-body", 0.0, 0.0);
        }
    }

    pub(crate) fn reveal(&mut self) {
        if let Study::Session { revealed, .. } = &mut self.study {
            *revealed = true;
        }
    }

    pub(crate) fn rate(&mut self, rating: Rating, tx: &mut Tx) {
        if self.local_action.is_some() {
            return;
        }
        let Study::Session {
            remaining,
            revealed: true,
            ..
        } = &self.study
        else {
            return;
        };
        let Some(card) = remaining.front() else {
            return;
        };
        let command = Command::Review {
            id: card.card_id.clone(),
            rating,
        };
        self.local_action = Some(Action::Review);
        self.dispatch(command, tx);
    }

    pub(crate) fn advance(&mut self, rated: bool, tx: &mut Tx) {
        if self.local_action == Some(Action::Review) {
            return;
        }
        if let Study::Session {
            remaining,
            revealed,
            reviewed,
            ..
        } = &mut self.study
        {
            remaining.pop_front();
            *revealed = false;
            *reviewed += usize::from(rated);
            if remaining.is_empty() {
                self.study = Study::Done(*reviewed);
            }
            tx.scroll_to_instant("study-body", 0.0, 0.0);
        }
    }

    pub(crate) fn resolve(&mut self, path: String, use_copy: bool, tx: &mut Tx) {
        if self.local_action.is_some() {
            return;
        }
        self.local_action = Some(Action::Resolve);
        self.dispatch(Command::Resolve { path, use_copy }, tx);
    }

    pub(crate) fn toggle_language(&mut self) {
        self.spanish = !self.spanish;
        #[cfg(target_arch = "wasm32")]
        {
            let lang = if self.spanish { "es" } else { "en" };
            core_web::save_ui_pref("margen-language", lang);
            rune::text::set_language(Some(lang));
        }
    }

    pub(crate) fn toggle_theme(&mut self) {
        self.light = !self.light;
        #[cfg(target_arch = "wasm32")]
        core_web::save_ui_pref("margen-theme", if self.light { "light" } else { "dark" });
    }
}

pub fn on_key(state: &mut WebAppState, event: KeyEvent, tx: &mut Tx) -> bool {
    if state.menu_open {
        if event.key == Key::Escape {
            state.menu_open = false;
            state.switch_guard = None;
            return true;
        }
        return false;
    }
    if state.auth.choosing && event.key == Key::Escape {
        if state.auth.review {
            state.auth.review = false;
        } else if state.connected {
            state.cancel_choosing();
        }
        return true;
    }
    if !state.connected
        || state.auth.choosing
        || state.pane != Pane::Study
        || state.conflicts_open
        || !matches!(state.study, Study::Session { .. })
        || event.mods.alt
        || event.mods.cmd
        || event.mods.ctrl
        || event.mods.logo
        || matches!(tx.focused(), Some("search"))
    {
        return false;
    }
    let Key::Text(key) = &event.key else {
        return false;
    };
    match key.as_str() {
        " " if !matches!(state.study, Study::Session { revealed: true, .. }) => state.reveal(),
        "s" => state.advance(false, tx),
        "1" | "2" | "3" | "4" => {
            if let Some(rating) = Rating::from_level(key.as_bytes()[0] - b'0') {
                state.rate(rating, tx);
            }
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod draft_tests {
    use super::*;

    #[test]
    fn the_source_editor_bounds_a_long_unicode_line_without_changing_it() {
        let line = "é文".repeat(EDITOR_CHUNK_BYTES);
        let source = format!("# Header\r\n\r\n{line}\r\n");
        let draft = Draft::new(&source);

        assert!(draft.chunks() > 1);
        assert!((0..draft.chunks()).all(|i| draft.chunk(i).text.len() <= EDITOR_CHUNK_BYTES * 2));
        assert_eq!(draft.text(), source);
        assert_eq!(draft.words(), source.split_whitespace().count());
        assert!(!draft.changed());
    }
}
