//! `@` context mentions and `/` slash commands for the AI composer.
//!
//! Everything here is pure: [`detect_popup`] reads the composer text and the caret and ranks
//! notes, folders and tags from the index; [`parse_leading_slash`] reads a command typed at the
//! start of a message; [`build_chips_context`] renders the attached notes within a character
//! budget from a [`VaultSnapshot`], so unsaved editor buffers win over the index.

#![cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the composer popups are drawn by the panel (Wave 2B)"
    )
)]

use std::collections::BTreeSet;

use core_config::AiPedagogy;
use core_index::Index;

use super::tools::VaultSnapshot;

/// The most rows a popup shows.
pub const MAX_ITEMS: usize = 8;

/// Something attached to the next message with `@`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextChip {
    /// A vault-relative note path.
    Note(String),
    /// A folder prefix without a trailing slash; `""` is the vault root.
    Folder(String),
    /// A tag with its leading `#`, such as `#biologia`.
    Tag(String),
}

impl ContextChip {
    /// The short text of the chip, such as `@Cell`, `@Bio/` or `#biologia`.
    pub fn label(&self) -> String {
        match self {
            Self::Note(path) => format!("@{}", note_title(path)),
            Self::Folder(folder) if folder.is_empty() => "@/".to_owned(),
            Self::Folder(folder) => format!("@{folder}/"),
            Self::Tag(tag) => format!("#{}", tag.trim_start_matches('#')),
        }
    }
}

/// A command typed as `/name` at the start of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashCommand {
    Tutor,
    Quiz,
    Feynman,
    Organize,
    Coverage,
    Weak,
    SelfTest,
    Diagram,
    Cards,
    Summarize,
    Explain,
    Improve,
    NewChat,
    Clear,
}

impl SlashCommand {
    pub const ALL: [Self; 14] = [
        Self::Tutor,
        Self::Quiz,
        Self::Feynman,
        Self::Organize,
        Self::Coverage,
        Self::Weak,
        Self::SelfTest,
        Self::Diagram,
        Self::Cards,
        Self::Summarize,
        Self::Explain,
        Self::Improve,
        Self::NewChat,
        Self::Clear,
    ];

    /// Every trigger, Spanish first where the two differ.
    pub fn triggers(self) -> &'static [&'static str] {
        match self {
            Self::Tutor => &["/tutor"],
            Self::Quiz => &["/examen", "/quiz"],
            Self::Feynman => &["/feynman"],
            Self::Organize => &["/ordenar", "/organize"],
            Self::Coverage => &["/cobertura", "/coverage"],
            Self::Weak => &["/debiles", "/weak"],
            Self::SelfTest => &["/autoevaluar", "/selftest"],
            Self::Diagram => &["/esquema", "/diagram"],
            Self::Cards => &["/tarjetas", "/cards"],
            Self::Summarize => &["/resumir", "/summarize"],
            Self::Explain => &["/explicar", "/explain"],
            Self::Improve => &["/mejorar", "/improve"],
            Self::NewChat => &["/nuevo", "/new"],
            Self::Clear => &["/limpiar", "/clear"],
        }
    }

    /// The trigger shown for the interface language.
    pub fn trigger(self, lang_es: bool) -> &'static str {
        let triggers = self.triggers();
        if lang_es {
            triggers[0]
        } else {
            triggers[triggers.len() - 1]
        }
    }

    pub fn description(self, lang_es: bool) -> &'static str {
        let (en, es) = match self {
            Self::Tutor => (
                "Socratic tutor: guiding questions and hints",
                "Tutor socrático: preguntas guía y pistas",
            ),
            Self::Quiz => (
                "Exam practice: one applied question with a rubric",
                "Simulacro: una pregunta aplicada con rúbrica",
            ),
            Self::Feynman => (
                "Feynman: explain it and get checked against your notes",
                "Feynman: explicalo y se contrasta con tus notas",
            ),
            Self::Organize => (
                "Organize headings, links and properties",
                "Ordenar títulos, enlaces y propiedades",
            ),
            Self::Coverage => (
                "Find topics without flashcards",
                "Buscar temas sin tarjetas",
            ),
            Self::Weak => (
                "Practice your weakest topics",
                "Practicar tus puntos débiles",
            ),
            Self::SelfTest => (
                "Add self-test question callouts",
                "Agregar callouts de autoevaluación",
            ),
            Self::Diagram => ("Draw a Mermaid concept map", "Dibujar un esquema Mermaid"),
            Self::Cards => (
                "Suggest new flashcards without duplicates",
                "Sugerir tarjetas nuevas sin duplicados",
            ),
            Self::Summarize => ("Summarize the note", "Resumir la nota"),
            Self::Explain => ("Explain in plain words", "Explicar con palabras simples"),
            Self::Improve => ("Improve the writing", "Mejorar la redacción"),
            Self::NewChat => ("Start a new chat", "Empezar un chat nuevo"),
            Self::Clear => ("Clear this chat", "Limpiar este chat"),
        };
        if lang_es { es } else { en }
    }

    /// The study style the command switches to, if any.
    pub fn pedagogy(self) -> Option<AiPedagogy> {
        match self {
            Self::Tutor => Some(AiPedagogy::SocraticTutor),
            Self::Quiz => Some(AiPedagogy::ExamCoach),
            Self::Feynman => Some(AiPedagogy::Feynman),
            _ => None,
        }
    }

    /// Commands handled by the panel itself, without a request.
    pub fn is_local(self) -> bool {
        matches!(self, Self::NewChat | Self::Clear)
    }

    /// Whether the command needs agent tools (vault reads or proposals).
    pub fn needs_agent(self) -> bool {
        matches!(
            self,
            Self::Organize
                | Self::Coverage
                | Self::Weak
                | Self::SelfTest
                | Self::Cards
                | Self::Quiz
        )
    }

    /// The instruction sent to the model. The user's own text after the command follows it.
    pub fn prompt(self) -> &'static str {
        match self {
            Self::Tutor => {
                "Act as my Socratic tutor on the topic of the supplied notes. Start by asking what I already know, then guide me with one question at a time."
            }
            Self::Quiz => {
                "Run exam practice on the supplied notes. Ask exactly one applied question with propose_quiz_question (include hints and rubric points), then wait for my answer and grade it with grade_student_answer."
            }
            Self::Feynman => {
                "Use the Feynman technique on the topic of the supplied notes: ask me to explain it in simple words, then wait for my explanation."
            }
            Self::Organize => {
                "Reorganize the supplied note: fix the heading hierarchy, group related ideas, suggest [[wikilinks]] only to notes that exist (check with search_vault) and useful YAML properties. Propose the changes with propose_edit_note; do not rewrite facts."
            }
            Self::Coverage => {
                "Audit the supplied notes for flashcard coverage: use get_existing_cards and read_note to find important topics that no flashcard covers, list them by note, and offer to propose cards for the gaps."
            }
            Self::Weak => {
                "Call get_study_overview to find my weakest notes (most failed cards) and practice them with me: ask one question at a time about the weakest topic and give progressive hints."
            }
            Self::SelfTest => {
                "Add self-test questions to the supplied note: propose, with propose_edit_note, collapsed callouts in the form `> [!question]- Question` followed by `> Answer` lines after the relevant sections."
            }
            Self::Diagram => {
                "Draw a concept map of the supplied notes as a Mermaid diagram in a ```mermaid code block, followed by a short explanation."
            }
            Self::Cards => {
                "Suggest new atomic flashcards for the supplied notes. First call get_existing_cards so you do not repeat existing cards, then call propose_flashcards."
            }
            Self::Summarize => "Summarize the supplied notes and their main points.",
            Self::Explain => "Explain the key ideas of the supplied notes in plain language.",
            Self::Improve => {
                "Rewrite the supplied text for clarity. Preserve its meaning and Markdown formatting."
            }
            Self::NewChat | Self::Clear => "",
        }
    }

    /// Finds a command by any of its triggers, with or without `/`, ignoring case.
    pub fn from_trigger(word: &str) -> Option<Self> {
        let word = word.trim().trim_start_matches('/').to_lowercase();
        if word.is_empty() {
            return None;
        }
        Self::ALL.into_iter().find(|command| {
            command
                .triggers()
                .iter()
                .any(|trigger| trigger[1..] == word)
        })
    }
}

/// A note, folder or tag the `@` popup offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionCandidate {
    pub chip: ContextChip,
    pub label: String,
    pub detail: String,
}

/// A command the `/` popup offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashCandidate {
    pub command: SlashCommand,
    pub trigger: &'static str,
    pub description: String,
}

/// The popup over the composer, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ComposerPopup {
    #[default]
    None,
    /// `start_byte` is where the `@` is.
    Mention {
        query: String,
        start_byte: usize,
        items: Vec<MentionCandidate>,
        selected: usize,
    },
    /// `start_byte` is where the `/` is, always 0.
    Slash {
        query: String,
        start_byte: usize,
        items: Vec<SlashCandidate>,
        selected: usize,
    },
}

impl ComposerPopup {
    pub fn is_open(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn len(&self) -> usize {
        match self {
            Self::None => 0,
            Self::Mention { items, .. } => items.len(),
            Self::Slash { items, .. } => items.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn selected(&self) -> usize {
        match self {
            Self::None => 0,
            Self::Mention { selected, .. } | Self::Slash { selected, .. } => *selected,
        }
    }

    /// Moves the highlighted row by `delta`, wrapping around.
    pub fn move_selection(&mut self, delta: isize) {
        let len = self.len();
        if let Self::Mention { selected, .. } | Self::Slash { selected, .. } = self
            && len > 0
        {
            *selected = (*selected as isize + delta).rem_euclid(len as isize) as usize;
        }
    }

    /// The query and start of the popup, to keep the highlighted row while the query is the same.
    fn key(&self) -> Option<(bool, &str, usize)> {
        match self {
            Self::None => None,
            Self::Mention {
                query, start_byte, ..
            } => Some((true, query, *start_byte)),
            Self::Slash {
                query, start_byte, ..
            } => Some((false, query, *start_byte)),
        }
    }

    /// Keeps the previous highlighted row when the popup still answers the same query.
    pub fn keep_selection_from(&mut self, previous: &Self) {
        if self.key().is_some() && self.key() == previous.key() {
            let keep = previous.selected().min(self.len().saturating_sub(1));
            if let Self::Mention { selected, .. } | Self::Slash { selected, .. } = self {
                *selected = keep;
            }
        }
    }
}

/// The popup for the composer `text` with the caret at `cursor_byte`.
///
/// A `/` at the very start of the message, before any whitespace, opens the command list. An `@`
/// at the start of a word opens the mention list: notes, folders and tags (only tags when the
/// query starts with `#`).
pub fn detect_popup(text: &str, cursor_byte: usize, index: &Index, lang_es: bool) -> ComposerPopup {
    let mut cursor = cursor_byte.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let before = &text[..cursor];
    if let Some(query) = before.strip_prefix('/')
        && !query.contains(char::is_whitespace)
    {
        let items = slash_items(query, lang_es);
        if items.is_empty() {
            return ComposerPopup::None;
        }
        return ComposerPopup::Slash {
            query: query.to_owned(),
            start_byte: 0,
            items,
            selected: 0,
        };
    }
    let start = before
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let Some(query) = before[start..].strip_prefix('@') else {
        return ComposerPopup::None;
    };
    let items = mention_items(index, query, lang_es);
    if items.is_empty() {
        return ComposerPopup::None;
    }
    ComposerPopup::Mention {
        query: query.to_owned(),
        start_byte: start,
        items,
        selected: 0,
    }
}

fn slash_items(query: &str, lang_es: bool) -> Vec<SlashCandidate> {
    let query = query.to_lowercase();
    let mut ranked: Vec<(u32, usize, SlashCandidate)> = Vec::new();
    for (order, command) in SlashCommand::ALL.into_iter().enumerate() {
        // The best trigger for the query; the interface language wins ties.
        let preferred = command.trigger(lang_es);
        let best = command
            .triggers()
            .iter()
            .filter_map(|trigger| {
                fuzzy_score(&trigger[1..], &query)
                    .map(|score| (score + u32::from(*trigger == preferred), *trigger))
            })
            .max_by_key(|(score, _)| *score);
        if let Some((score, trigger)) = best {
            ranked.push((
                score,
                order,
                SlashCandidate {
                    command,
                    trigger,
                    description: command.description(lang_es).to_owned(),
                },
            ));
        }
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked
        .into_iter()
        .take(MAX_ITEMS)
        .map(|(_, _, item)| item)
        .collect()
}

fn mention_items(index: &Index, query: &str, lang_es: bool) -> Vec<MentionCandidate> {
    if let Some(tag) = query.strip_prefix('#') {
        return tag_items(index, tag, MAX_ITEMS, lang_es);
    }
    let notes: Vec<MentionCandidate> = index
        .quick_switch(query, MAX_ITEMS)
        .into_iter()
        .map(|found| MentionCandidate {
            label: found.title.clone(),
            detail: found.path.as_str().to_owned(),
            chip: ContextChip::Note(found.path.as_str().to_owned()),
        })
        .collect();
    let folders = folder_items(index, query, 3, lang_es);
    let tags = if query.is_empty() {
        Vec::new()
    } else {
        tag_items(index, query, 2, lang_es)
    };
    // Notes first, but leave room for the best folders and tags.
    let reserved = folders.len() + tags.len();
    let mut items: Vec<MentionCandidate> = notes
        .into_iter()
        .take(MAX_ITEMS.saturating_sub(reserved).max(MAX_ITEMS / 2))
        .collect();
    items.extend(folders);
    items.extend(tags);
    items.truncate(MAX_ITEMS);
    items
}

fn folder_items(index: &Index, query: &str, limit: usize, lang_es: bool) -> Vec<MentionCandidate> {
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for path in index.paths() {
        let mut folder = path.as_str();
        while let Some((parent, _)) = folder.rsplit_once('/') {
            *counts.entry(parent.to_owned()).or_default() += 1;
            folder = parent;
        }
    }
    let query = query.to_lowercase();
    let mut ranked: Vec<(u32, String, usize)> = counts
        .into_iter()
        .filter_map(|(folder, count)| {
            fuzzy_score(&folder, &query).map(|score| (score, folder, count))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, folder, count)| MentionCandidate {
            label: format!("{folder}/"),
            detail: notes_count(count, lang_es),
            chip: ContextChip::Folder(folder),
        })
        .collect()
}

fn tag_items(index: &Index, query: &str, limit: usize, lang_es: bool) -> Vec<MentionCandidate> {
    let query = query.to_lowercase();
    let mut ranked: Vec<(u32, usize, String)> = index
        .tags()
        .into_iter()
        .filter_map(|tag| fuzzy_score(&tag.tag, &query).map(|score| (score, tag.count, tag.tag)))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, count, tag)| MentionCandidate {
            label: format!("#{tag}"),
            detail: notes_count(count, lang_es),
            chip: ContextChip::Tag(format!("#{tag}")),
        })
        .collect()
}

fn notes_count(count: usize, lang_es: bool) -> String {
    match (lang_es, count) {
        (false, 1) => "1 note".to_owned(),
        (false, count) => format!("{count} notes"),
        (true, 1) => "1 nota".to_owned(),
        (true, count) => format!("{count} notas"),
    }
}

/// Scores `candidate` against a lowercase `query`: an exact match beats a prefix, a prefix beats
/// a word start, a word start beats a substring, and a substring beats a subsequence. `None` when
/// the query's characters do not appear in order. An empty query matches everything weakly.
pub fn fuzzy_score(candidate: &str, query: &str) -> Option<u32> {
    if query.is_empty() {
        return Some(1);
    }
    let haystack = candidate.to_lowercase();
    if haystack == query {
        return Some(1000);
    }
    if haystack.starts_with(query) {
        return Some(800 - haystack.len().min(200) as u32);
    }
    if let Some(at) = haystack.find(query) {
        let word_start = haystack[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| !ch.is_alphanumeric());
        let base = if word_start { 600 } else { 400 };
        return Some(base - haystack.len().min(200) as u32);
    }
    let mut chars = haystack.chars();
    let mut gaps = 0u32;
    for wanted in query.chars() {
        let mut found = false;
        for ch in chars.by_ref() {
            if ch == wanted {
                found = true;
                break;
            }
            gaps += 1;
        }
        if !found {
            return None;
        }
    }
    Some(200u32.saturating_sub(gaps.min(199)))
}

/// Parses `/command rest` at the start of `text`. Returns the command and the trimmed rest.
pub fn parse_leading_slash(text: &str) -> Option<(SlashCommand, &str)> {
    let text = text.trim_start();
    let body = text.strip_prefix('/')?;
    let end = body.find(char::is_whitespace).unwrap_or(body.len());
    let command = SlashCommand::from_trigger(&body[..end])?;
    Some((command, body[end..].trim()))
}

/// Renders the attached notes, folders and tags as reference text of at most `budget_chars`
/// characters. Returns the text and how many notes it includes (fully or cut).
pub fn build_chips_context(
    chips: &[ContextChip],
    snapshot: &VaultSnapshot,
    budget_chars: usize,
) -> (String, usize) {
    let mut out = String::new();
    let mut remaining = budget_chars;
    let mut included = BTreeSet::new();
    for chip in chips {
        if remaining == 0 {
            break;
        }
        let notes: Vec<String> = match chip {
            ContextChip::Note(path) => vec![path.clone()],
            ContextChip::Folder(folder) => notes_in_folder(snapshot, folder),
            ContextChip::Tag(tag) => notes_with_tag(&snapshot.index, tag),
        };
        let header = match chip {
            ContextChip::Note(_) => None,
            ContextChip::Folder(folder) => Some(format!(
                "Attached folder: {}/ ({} notes)\n",
                folder,
                notes.len()
            )),
            ContextChip::Tag(tag) => Some(format!(
                "Attached tag: #{} ({} notes)\n",
                tag.trim_start_matches('#'),
                notes.len()
            )),
        };
        if let Some(header) = header {
            let chunk = separated(&out, &header);
            push_bounded(&mut out, &mut remaining, &chunk);
        }
        for path in notes {
            if remaining == 0 {
                break;
            }
            if !included.insert(path.clone()) {
                continue;
            }
            let Ok(body) = snapshot.read_note_body(&path) else {
                continue;
            };
            let block = format!("Note: {path}\n\n{}", body.trim_end());
            let chunk = separated(&out, &block);
            push_bounded(&mut out, &mut remaining, &chunk);
        }
    }
    (out, included.len())
}

fn separated(out: &str, block: &str) -> String {
    if out.is_empty() {
        block.to_owned()
    } else {
        format!("\n\n{block}")
    }
}

/// Appends as much of `text` as fits, cutting at a character boundary.
fn push_bounded(out: &mut String, remaining: &mut usize, text: &str) {
    match text.char_indices().nth(*remaining) {
        None => {
            out.push_str(text);
            *remaining -= text.chars().count();
        }
        Some((end, _)) => {
            out.push_str(&text[..end]);
            *remaining = 0;
        }
    }
}

/// Notes under `folder` (the whole vault for `""`), sorted.
pub fn notes_in_folder(snapshot: &VaultSnapshot, folder: &str) -> Vec<String> {
    let folder = folder.trim_matches('/');
    snapshot
        .known_paths()
        .into_iter()
        .filter(|path| {
            folder.is_empty()
                || path
                    .strip_prefix(folder)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .collect()
}

/// Notes carrying `tag` (with or without `#`) or a tag nested under it, sorted.
pub fn notes_with_tag(index: &Index, tag: &str) -> Vec<String> {
    let wanted = core_index::canonical_tag(tag.trim().trim_start_matches('#'));
    if wanted.is_empty() {
        return Vec::new();
    }
    let nested = format!("{wanted}/");
    let mut notes: Vec<String> = index
        .notes()
        .filter(|note| {
            note.tags.iter().any(|tag| {
                let tag = core_index::canonical_tag(tag.trim_start_matches('#'));
                tag == wanted || tag.starts_with(&nested)
            })
        })
        .map(|note| note.path.as_str().to_owned())
        .collect();
    notes.sort();
    notes
}

fn note_title(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use core_vault::VaultPath;

    use super::*;

    fn index() -> Index {
        let mut index = Index::default();
        for (path, source) in [
            ("Bio/Cell.md", "# Cell\n\n#biologia\n\nMembrane."),
            ("Bio/Unit/Photosynthesis.md", "#biologia/plantas\n\nLight."),
            ("History/Rome.md", "#historia\n\nRome."),
            ("Inbox.md", "Loose note."),
        ] {
            index.upsert(VaultPath::new(path).unwrap(), source);
        }
        index
    }

    #[test]
    fn an_at_sign_at_a_word_start_opens_mentions() {
        let index = index();
        let text = "Compare @cel";
        let popup = detect_popup(text, text.len(), &index, false);
        let ComposerPopup::Mention {
            query,
            start_byte,
            items,
            ..
        } = popup
        else {
            panic!("expected a mention popup");
        };
        assert_eq!(query, "cel");
        assert_eq!(start_byte, 8);
        assert_eq!(items[0].chip, ContextChip::Note("Bio/Cell.md".into()));
        assert!(items.len() <= MAX_ITEMS);
        // An address is not a mention, and a caret before the @ closes the popup.
        assert_eq!(
            detect_popup("mail a@b", 8, &index, false),
            ComposerPopup::None
        );
        assert_eq!(detect_popup(text, 3, &index, false), ComposerPopup::None);
    }

    #[test]
    fn mentions_offer_folders_and_hash_queries_offer_tags() {
        let index = index();
        let ComposerPopup::Mention { items, .. } = detect_popup("@bio", 4, &index, true) else {
            panic!("expected a mention popup");
        };
        assert!(
            items
                .iter()
                .any(|item| item.chip == ContextChip::Folder("Bio".into())
                    && item.detail == "2 notas")
        );
        let ComposerPopup::Mention { items, .. } = detect_popup("@#bio", 5, &index, false) else {
            panic!("expected a tag popup");
        };
        assert_eq!(items[0].chip, ContextChip::Tag("#biologia".into()));
        assert!(
            items
                .iter()
                .all(|item| matches!(item.chip, ContextChip::Tag(_)))
        );
    }

    #[test]
    fn a_slash_only_at_the_start_opens_commands_in_both_languages() {
        let index = index();
        let ComposerPopup::Slash { items, .. } = detect_popup("/ord", 4, &index, true) else {
            panic!("expected a slash popup");
        };
        assert_eq!(items[0].command, SlashCommand::Organize);
        assert_eq!(items[0].trigger, "/ordenar");
        let ComposerPopup::Slash { items, .. } = detect_popup("/orga", 5, &index, false) else {
            panic!("expected a slash popup");
        };
        assert_eq!(items[0].command, SlashCommand::Organize);
        assert_eq!(items[0].trigger, "/organize");
        // The Spanish UI still finds an English alias.
        let ComposerPopup::Slash { items, .. } = detect_popup("/summ", 5, &index, true) else {
            panic!("expected a slash popup");
        };
        assert_eq!(items[0].command, SlashCommand::Summarize);
        assert_eq!(items[0].trigger, "/summarize");
        assert_eq!(
            detect_popup("see /ord", 8, &index, false),
            ComposerPopup::None
        );
        assert_eq!(
            detect_popup("/ordenar now", 12, &index, false),
            ComposerPopup::None
        );
    }

    #[test]
    fn leading_slash_commands_parse_with_their_rest() {
        assert_eq!(
            parse_leading_slash("/examen capítulo 3"),
            Some((SlashCommand::Quiz, "capítulo 3"))
        );
        assert_eq!(
            parse_leading_slash("  /QUIZ"),
            Some((SlashCommand::Quiz, ""))
        );
        assert_eq!(
            parse_leading_slash("/debiles\nde biología"),
            Some((SlashCommand::Weak, "de biología"))
        );
        assert_eq!(
            parse_leading_slash("/new"),
            Some((SlashCommand::NewChat, ""))
        );
        assert_eq!(parse_leading_slash("/unknown x"), None);
        assert_eq!(parse_leading_slash("no /tutor"), None);
        for command in SlashCommand::ALL {
            for trigger in command.triggers() {
                assert_eq!(SlashCommand::from_trigger(trigger), Some(command));
            }
            assert!(!command.description(true).is_empty());
            assert!(command.is_local() || !command.prompt().is_empty());
        }
    }

    #[test]
    fn fuzzy_ranking_prefers_prefixes_over_substrings_and_subsequences() {
        let exact = fuzzy_score("bio", "bio").unwrap();
        let prefix = fuzzy_score("biology", "bio").unwrap();
        let word = fuzzy_score("cell-bio", "bio").unwrap();
        let inner = fuzzy_score("symbiosis", "bio").unwrap();
        let sparse = fuzzy_score("b-i-o", "bio").unwrap();
        assert!(exact > prefix && prefix > word && word > inner && inner > sparse);
        assert_eq!(fuzzy_score("history", "bio"), None);
    }

    #[test]
    fn chip_context_uses_live_buffers_and_stays_within_budget() {
        let mut snapshot = VaultSnapshot::new(Arc::new(index()));
        snapshot.dirty_notes.insert(
            "Bio/Cell.md".into(),
            "#biologia\n\nUnsaved membrane.".into(),
        );
        let chips = [
            ContextChip::Folder("Bio".into()),
            ContextChip::Note("Bio/Cell.md".into()),
        ];
        let (text, notes) = build_chips_context(&chips, &snapshot, 10_000);
        assert_eq!(notes, 2, "a note attached twice counts once");
        assert!(text.starts_with("Attached folder: Bio/ (2 notes)"));
        assert!(text.contains("Unsaved membrane."));
        assert!(text.contains("Note: Bio/Unit/Photosynthesis.md"));
        assert_eq!(text.matches("Note: Bio/Cell.md").count(), 1);
        assert!(!text.contains("Rome"));

        let (tagged, notes) =
            build_chips_context(&[ContextChip::Tag("#biologia".into())], &snapshot, 10_000);
        assert_eq!(notes, 2, "nested tags are included");
        assert!(tagged.starts_with("Attached tag: #biologia (2 notes)"));

        let (root, notes) =
            build_chips_context(&[ContextChip::Folder(String::new())], &snapshot, 10_000);
        assert_eq!(notes, 4);
        assert!(root.contains("Loose note."));

        let (cut, _) = build_chips_context(&chips, &snapshot, 40);
        assert_eq!(cut.chars().count(), 40);
        assert_eq!(
            ContextChip::Folder(String::new()).label(),
            "@/",
            "the root has a label"
        );
        assert_eq!(ContextChip::Note("Bio/Cell.md".into()).label(), "@Cell");
    }
}
