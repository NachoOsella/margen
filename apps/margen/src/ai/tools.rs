//! The agent's tool executor: read tools over an immutable vault snapshot, and proposal tools
//! that only record what the user will review.
//!
//! Nothing here writes to the vault. Read tools see the index (with unsaved editor buffers
//! folded in), cached bodies, the study summary, and, when a vault root is given, Markdown files
//! read on demand through a validated [`VaultPath`]. Hidden folders such as `.app/` and `.git/`
//! are never readable. Every call leaves a [`ToolTraceEntry`] whose `summary` and `note_path`
//! carry metadata only, so they are safe to log; `detail` echoes model-supplied arguments (such
//! as a search query) for the panel and must not be written to logs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use core_ai::{
    AgentToolCall, AgentToolName, CreateNoteProposal, EditNoteProposal, FlashcardsProposal,
    GradeLevel, ListFolderArgs, PROPOSAL_PENDING_OUTPUT, QuizQuestionProposal, ReadNoteArgs,
    SearchVaultArgs, StudentGradeProposal, StudyOverviewArgs, ToolCall, ToolExecutor, ToolResult,
    VAULT_READS_DISABLED_OUTPUT,
};
use core_index::Index;
use core_vault::VaultPath;

use super::diff::{self, DiffError, NoteDiff};

/// Characters a tool output may hold before it is cut.
pub const MAX_TOOL_OUTPUT_CHARS: usize = 16_000;
/// Largest note read from disk on demand.
const MAX_DISK_NOTE_BYTES: u64 = 4 * 1024 * 1024;
/// Largest note a create proposal may hold.
const MAX_NEW_NOTE_CHARS: usize = 200_000;
/// Entries listed per section before a list is cut.
const MAX_LIST_ENTRIES: usize = 200;
const MAX_BACKLINKS: usize = 50;
const MAX_CARD_FIELD_CHARS: usize = 240;

#[derive(Clone, Debug, Default)]
pub struct StudyExamSnapshot {
    pub id: String,
    pub title: String,
    pub date: String,
    pub days_left: i64,
    pub due_cards: usize,
    pub new_cards: usize,
    pub total_cards: usize,
    pub behind_pace: bool,
    pub scope_paths: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct WeakNoteStat {
    pub path: String,
    pub again_count: usize,
    pub total_reviews: usize,
    pub lapse_rate_pct: u8,
    pub due_cards: usize,
}

#[derive(Clone, Debug, Default)]
pub struct StudySnapshot {
    pub due_cards: usize,
    pub new_cards: usize,
    pub mature_cards: usize,
    pub total_cards: usize,
    pub retention_pct: Option<u8>,
    pub weak_notes: Vec<WeakNoteStat>,
    pub exams: Vec<StudyExamSnapshot>,
    pub notes_without_cards: Vec<String>,
}

/// What the agent may see of the vault for one turn.
#[derive(Clone)]
pub struct VaultSnapshot {
    pub index: Arc<Index>,
    /// Vault-relative path -> unsaved editor text. Takes precedence over the index and disk.
    pub dirty_notes: BTreeMap<String, String>,
    /// Vault-relative path -> full Markdown body, when the caller already has it.
    pub note_bodies: BTreeMap<String, String>,
    /// Root for on-demand, read-only Markdown reads. Never used for hidden folders or for files
    /// that resolve outside it.
    pub vault_root: Option<PathBuf>,
    pub study: StudySnapshot,
    pub allow_vault_reads: bool,
}

impl VaultSnapshot {
    /// A snapshot over `index` with nothing else attached and vault reads allowed.
    pub fn new(index: Arc<Index>) -> Self {
        Self {
            index,
            dirty_notes: BTreeMap::new(),
            note_bodies: BTreeMap::new(),
            vault_root: None,
            study: StudySnapshot::default(),
            allow_vault_reads: true,
        }
    }

    /// The current Markdown of a note: the unsaved buffer, then a cached body, then the index,
    /// then the file under `vault_root`. Errors are short and never quote note contents.
    pub fn read_note_body(&self, path: &str) -> Result<String, String> {
        let path = self.resolve_note_path(path)?;
        self.body_of(&path)
            .ok_or_else(|| format!("No note found at {path}."))
    }

    /// Normalizes a model-supplied note path and matches it to a known note: exactly, then
    /// case-insensitively, then with `.md` appended. Unknown but valid paths are returned as is.
    pub fn resolve_note_path(&self, path: &str) -> Result<VaultPath, String> {
        let path = checked_path(path)?;
        if self.knows(&path) {
            return Ok(path);
        }
        let mut candidates = vec![path.as_str().to_string()];
        if !path.is_markdown() {
            candidates.push(format!("{path}.md"));
        }
        for candidate in candidates {
            let folded = candidate.to_lowercase();
            if let Some(found) = self
                .known_paths()
                .into_iter()
                .find(|known| known.to_lowercase() == folded)
            {
                return checked_path(&found);
            }
            if let Ok(exact) = VaultPath::new(&candidate)
                && self.on_disk(&exact)
            {
                return Ok(exact);
            }
        }
        if !path.is_markdown() {
            return Err(format!(
                "{path} is not a Markdown note. Note paths end in .md."
            ));
        }
        Ok(path)
    }

    fn knows(&self, path: &VaultPath) -> bool {
        self.dirty_notes.contains_key(path.as_str())
            || self.note_bodies.contains_key(path.as_str())
            || self.index.contains(path)
            || self.on_disk(path)
    }

    fn body_of(&self, path: &VaultPath) -> Option<String> {
        if let Some(text) = self.dirty_notes.get(path.as_str()) {
            return Some(text.clone());
        }
        if let Some(text) = self.note_bodies.get(path.as_str()) {
            return Some(text.clone());
        }
        if let Some(note) = self.index.note(path) {
            return Some(note.source().to_string());
        }
        let root = self.vault_root.as_deref()?;
        read_from_disk(root, path).ok()
    }

    fn on_disk(&self, path: &VaultPath) -> bool {
        self.vault_root
            .as_deref()
            .is_some_and(|root| disk_file(root, path).is_some())
    }

    /// Every visible Markdown path the snapshot knows, sorted and deduplicated.
    pub fn known_paths(&self) -> BTreeSet<String> {
        self.index
            .paths()
            .map(|path| path.as_str().to_string())
            .chain(self.dirty_notes.keys().cloned())
            .chain(self.note_bodies.keys().cloned())
            .filter_map(|path| VaultPath::new(&path).ok())
            .filter(|path| path.is_markdown() && !is_hidden(path))
            .map(|path| path.as_str().to_string())
            .collect()
    }
}

/// A validated proposal waiting for the user.
#[derive(Clone, Debug)]
pub enum ToolProposal {
    EditNote(EditNoteProposal, NoteDiff),
    CreateNote(CreateNoteProposal),
    Flashcards(FlashcardsProposal),
    QuizQuestion(QuizQuestionProposal),
    StudentGrade(StudentGradeProposal),
}

/// What the panel shows for one tool call. `summary`, `name`, `note_path` and `char_count` are
/// metadata; `detail` may echo the model's arguments and is for display only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolTraceEntry {
    pub call_id: String,
    pub name: String,
    pub summary: String,
    pub detail: Option<String>,
    pub is_error: bool,
    pub note_path: Option<String>,
    /// Characters of output returned to the model.
    pub char_count: usize,
}

/// Runs the agent's tools against a [`VaultSnapshot`]. Never writes to the vault.
pub struct VaultToolExecutor {
    snapshot: VaultSnapshot,
    cancelled: Arc<AtomicBool>,
    proposals: Vec<ToolProposal>,
    traces: Vec<ToolTraceEntry>,
}

/// The outcome of one tool before it becomes a result and a trace.
struct Outcome {
    output: String,
    is_error: bool,
    summary: String,
    detail: Option<String>,
    note_path: Option<String>,
}

impl Outcome {
    fn ok(output: String, summary: impl Into<String>) -> Self {
        Self {
            output,
            is_error: false,
            summary: summary.into(),
            detail: None,
            note_path: None,
        }
    }

    fn error(output: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            is_error: true,
            summary: summary.into(),
            detail: None,
            note_path: None,
        }
    }

    fn path(mut self, path: impl Into<String>) -> Self {
        self.note_path = Some(path.into());
        self
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        if !detail.is_empty() {
            self.detail = Some(clip(&detail, 200));
        }
        self
    }
}

impl VaultToolExecutor {
    /// Folds unsaved buffers into a copy of the index so search, links and tags see them.
    pub fn new(mut snapshot: VaultSnapshot, cancelled: Arc<AtomicBool>) -> Self {
        let dirty: Vec<(VaultPath, &String)> = snapshot
            .dirty_notes
            .iter()
            .filter_map(|(path, text)| Some((VaultPath::new(path).ok()?, text)))
            .filter(|(path, _)| path.is_markdown() && !is_hidden(path))
            .collect();
        if !dirty.is_empty() {
            let mut index = (*snapshot.index).clone();
            for (path, text) in dirty {
                index.upsert(path, text);
            }
            snapshot.index = Arc::new(index);
        }
        // Key dirty buffers by their normalized path so lookups agree with the index.
        snapshot.dirty_notes = std::mem::take(&mut snapshot.dirty_notes)
            .into_iter()
            .map(|(path, text)| {
                let key = VaultPath::new(&path).map_or(path, |path| path.as_str().to_string());
                (key, text)
            })
            .collect();
        Self {
            snapshot,
            cancelled,
            proposals: Vec::new(),
            traces: Vec::new(),
        }
    }

    /// The folded snapshot the tools read, for tests that check unsaved buffers were merged.
    #[cfg(test)]
    pub fn snapshot(&self) -> &VaultSnapshot {
        &self.snapshot
    }

    pub fn drain_proposals(&mut self) -> Vec<ToolProposal> {
        std::mem::take(&mut self.proposals)
    }

    pub fn drain_traces(&mut self) -> Vec<ToolTraceEntry> {
        std::mem::take(&mut self.traces)
    }

    fn finish(&mut self, call: &ToolCall, name: String, outcome: Outcome) -> ToolResult {
        let output = cap_output(outcome.output);
        self.traces.push(ToolTraceEntry {
            call_id: call.call_id.clone(),
            name,
            summary: outcome.summary,
            detail: outcome.detail,
            is_error: outcome.is_error,
            note_path: outcome.note_path,
            char_count: output.chars().count(),
        });
        if outcome.is_error {
            ToolResult::error(call.call_id.clone(), output)
        } else {
            ToolResult::ok(call.call_id.clone(), output)
        }
    }

    fn run(&mut self, call: AgentToolCall) -> Outcome {
        match call {
            AgentToolCall::SearchVault(args) => self.search_vault(&args),
            AgentToolCall::ReadNote(args) => self.read_note(&args),
            AgentToolCall::ListFolder(args) => self.list_folder(&args),
            AgentToolCall::GetLinks(args) => self.get_links(&args.path),
            AgentToolCall::ListTags(args) => self.list_tags(args.prefix.as_deref()),
            AgentToolCall::GetStudyOverview(args) => self.study_overview(&args),
            AgentToolCall::GetExistingCards(args) => self.existing_cards(&args.path),
            AgentToolCall::ProposeEditNote(proposal) => self.propose_edit(proposal),
            AgentToolCall::ProposeCreateNote(proposal) => self.propose_create(proposal),
            AgentToolCall::ProposeFlashcards(proposal) => self.propose_flashcards(proposal),
            AgentToolCall::ProposeQuizQuestion(proposal) => self.propose_quiz(proposal),
            AgentToolCall::GradeStudentAnswer(proposal) => self.grade(proposal),
        }
    }

    // ---- Read tools -------------------------------------------------------------------------

    fn search_vault(&self, args: &SearchVaultArgs) -> Outcome {
        let query = args.query.trim();
        if query.is_empty() {
            return Outcome::error("query is empty.", "Empty search");
        }
        let hits = match self.snapshot.index.search(query, args.limit()) {
            Ok(hits) => hits,
            Err(error) => {
                return Outcome::error(
                    format!("Invalid search query: {error}."),
                    "Invalid search query",
                )
                .detail(query);
            }
        };
        let hits: Vec<_> = hits
            .into_iter()
            .filter(|hit| !is_hidden(&hit.path))
            .collect();
        if hits.is_empty() {
            return Outcome::ok(
                "No notes matched. Try fewer or different words.".into(),
                "Searched the vault: no results",
            )
            .detail(query);
        }
        let mut out = format!("{} matching notes:\n", hits.len());
        for (rank, hit) in hits.iter().enumerate() {
            let _ = writeln!(out, "{}. {} (title: {})", rank + 1, hit.path, hit.title);
            for snippet in hit.snippets.iter().take(3) {
                let _ = writeln!(out, "   L{}: {}", snippet.line, clip(&snippet.text, 200));
            }
        }
        Outcome::ok(out, format!("Searched the vault: {} results", hits.len())).detail(query)
    }

    fn read_note(&self, args: &ReadNoteArgs) -> Outcome {
        let path = match self.snapshot.resolve_note_path(&args.path) {
            Ok(path) => path,
            Err(error) => return Outcome::error(error, "Invalid note path"),
        };
        let Some(body) = self.snapshot.body_of(&path) else {
            return Outcome::error(
                format!("No note found at {path}. Use search_vault or list_folder to find it."),
                "Note not found",
            )
            .path(path.as_str());
        };
        let lines: Vec<&str> = body.lines().collect();
        let total = lines.len();
        let start = args.start_line();
        if total == 0 {
            return Outcome::ok(format!("{path} is empty."), "Read an empty note")
                .path(path.as_str());
        }
        if start > total {
            return Outcome::error(
                format!("{path} has {total} lines; start_line {start} is past the end."),
                "Read past the end of a note",
            )
            .path(path.as_str());
        }
        let mut out = String::new();
        let mut last = start - 1;
        let budget = MAX_TOOL_OUTPUT_CHARS - 300;
        let mut used = 0;
        for (offset, line) in lines[start - 1..].iter().take(args.max_lines()).enumerate() {
            let number = start + offset;
            let row = format!("{number:>5}| {line}\n");
            let len = row.chars().count();
            if used + len > budget && number > start {
                break;
            }
            used += len;
            out.push_str(&row);
            last = number;
        }
        let mut header = format!("{path} (lines {start}-{last} of {total}");
        if self.snapshot.dirty_notes.contains_key(path.as_str()) {
            header.push_str(", includes unsaved edits");
        }
        header.push_str("):\n");
        if last < total {
            let _ = writeln!(
                out,
                "... {} more lines. Call read_note with start_line={} to continue.",
                total - last,
                last + 1
            );
        }
        Outcome::ok(
            header + &out,
            format!("Read lines {start}-{last} of {total}"),
        )
        .path(path.as_str())
    }

    fn list_folder(&self, args: &ListFolderArgs) -> Outcome {
        let folder = args.folder();
        let folder = if folder.is_empty() {
            String::new()
        } else {
            match checked_path(folder) {
                Ok(path) => path.as_str().to_string(),
                Err(error) => return Outcome::error(error, "Invalid folder path"),
            }
        };
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{}/", folder.to_lowercase())
        };
        let under: Vec<String> = self
            .snapshot
            .known_paths()
            .into_iter()
            .filter(|path| path.to_lowercase().starts_with(&prefix))
            .collect();
        let shown = if folder.is_empty() {
            "/"
        } else {
            folder.as_str()
        };
        if under.is_empty() {
            return Outcome::error(
                format!(
                    "No notes under '{shown}'. Call list_folder with an empty path to see the root."
                ),
                "Folder not found",
            )
            .path(folder);
        }
        let mut out = String::new();
        if args.recursive() {
            let _ = writeln!(out, "{} notes under {shown} (recursive):", under.len());
            for path in under.iter().take(MAX_LIST_ENTRIES * 2) {
                let _ = writeln!(out, "- {path}");
            }
            if under.len() > MAX_LIST_ENTRIES * 2 {
                let _ = writeln!(out, "... {} more", under.len() - MAX_LIST_ENTRIES * 2);
            }
            let count = under.len();
            return Outcome::ok(out, format!("Listed {count} notes recursively")).path(folder);
        }
        let mut subfolders: BTreeMap<String, usize> = BTreeMap::new();
        let mut notes = Vec::new();
        for path in &under {
            let rest = &path[prefix.len()..];
            match rest.split_once('/') {
                Some((sub, _)) => {
                    let full = path[..prefix.len() + sub.len()].to_string();
                    *subfolders.entry(full).or_default() += 1;
                }
                None => notes.push(path.as_str()),
            }
        }
        let _ = writeln!(out, "Folder {shown}:");
        if !subfolders.is_empty() {
            let _ = writeln!(out, "Subfolders ({}):", subfolders.len());
            for (sub, count) in subfolders.iter().take(MAX_LIST_ENTRIES) {
                let _ = writeln!(out, "- {sub}/ ({count} notes)");
            }
        }
        if !notes.is_empty() {
            let _ = writeln!(out, "Notes ({}):", notes.len());
            for note in notes.iter().take(MAX_LIST_ENTRIES) {
                let _ = writeln!(out, "- {note}");
            }
            if notes.len() > MAX_LIST_ENTRIES {
                let _ = writeln!(out, "... {} more", notes.len() - MAX_LIST_ENTRIES);
            }
        }
        Outcome::ok(
            out,
            format!(
                "Listed {} notes and {} folders",
                notes.len(),
                subfolders.len()
            ),
        )
        .path(folder)
    }

    fn get_links(&self, path: &str) -> Outcome {
        let path = match self.snapshot.resolve_note_path(path) {
            Ok(path) => path,
            Err(error) => return Outcome::error(error, "Invalid note path"),
        };
        let index = &self.snapshot.index;
        let Some(note) = index.note(&path) else {
            return Outcome::error(
                format!("{path} is not in the vault index."),
                "Note not found",
            )
            .path(path.as_str());
        };
        let backlinks: Vec<_> = index
            .backlinks(&path)
            .into_iter()
            .filter(|link| !is_hidden(&link.source))
            .collect();
        let mut outgoing: BTreeSet<String> = BTreeSet::new();
        let mut unresolved: BTreeSet<String> = BTreeSet::new();
        for link in &note.links {
            let target = link.target.trim();
            if target.is_empty() {
                continue;
            }
            match index.resolve(&path, target) {
                Some(resolved) => {
                    outgoing.insert(format!("[[{target}]] -> {resolved}"));
                }
                None => {
                    unresolved.insert(format!("[[{target}]]"));
                }
            }
        }
        let mut out = format!("Links of {path}:\n");
        let _ = writeln!(out, "Backlinks ({}):", backlinks.len());
        for link in backlinks.iter().take(MAX_BACKLINKS) {
            let _ = writeln!(
                out,
                "- {} L{}: {}",
                link.source,
                link.line,
                clip(&link.context, 200)
            );
        }
        if backlinks.len() > MAX_BACKLINKS {
            let _ = writeln!(out, "... {} more", backlinks.len() - MAX_BACKLINKS);
        }
        let _ = writeln!(out, "Outgoing links ({}):", outgoing.len());
        for link in outgoing.iter().take(MAX_LIST_ENTRIES) {
            let _ = writeln!(out, "- {link}");
        }
        let _ = writeln!(out, "Unresolved links ({}):", unresolved.len());
        for link in unresolved.iter().take(MAX_LIST_ENTRIES) {
            let _ = writeln!(out, "- {link}");
        }
        Outcome::ok(
            out,
            format!(
                "{} backlinks, {} outgoing, {} unresolved",
                backlinks.len(),
                outgoing.len(),
                unresolved.len()
            ),
        )
        .path(path.as_str())
    }

    fn list_tags(&self, prefix: Option<&str>) -> Outcome {
        let prefix = prefix
            .map(|prefix| core_index::canonical_tag(prefix.trim().trim_start_matches('#')))
            .unwrap_or_default();
        let tags: Vec<_> = self
            .snapshot
            .index
            .tags()
            .into_iter()
            .filter(|tag| core_index::canonical_tag(&tag.tag).starts_with(&prefix))
            .collect();
        if tags.is_empty() {
            let message = if prefix.is_empty() {
                "The vault has no tags.".to_string()
            } else {
                format!("No tags start with #{prefix}.")
            };
            return Outcome::ok(message, "Listed 0 tags");
        }
        let mut out = format!("{} tags (notes using each):\n", tags.len());
        for tag in tags.iter().take(MAX_LIST_ENTRIES * 2) {
            let _ = writeln!(out, "#{} ({})", tag.tag, tag.count);
        }
        if tags.len() > MAX_LIST_ENTRIES * 2 {
            let _ = writeln!(out, "... {} more", tags.len() - MAX_LIST_ENTRIES * 2);
        }
        Outcome::ok(out, format!("Listed {} tags", tags.len()))
    }

    fn study_overview(&self, args: &StudyOverviewArgs) -> Outcome {
        let study = &self.snapshot.study;
        let scope = args
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|scope| !scope.is_empty());
        if study.total_cards == 0 && study.exams.is_empty() && study.notes_without_cards.is_empty()
        {
            return Outcome::ok(
                "No study data yet: the vault has no flashcards or exams. Notes become decks when tagged #flashcards.".into(),
                "Study overview: no data",
            );
        }

        let exam = scope.and_then(|scope| {
            study
                .exams
                .iter()
                .find(|exam| exam.id == scope || exam.title.eq_ignore_ascii_case(scope))
        });
        let filter = Scope::new(scope, exam, &self.snapshot.index);

        let mut out = String::new();
        match (scope, exam) {
            (_, Some(exam)) => {
                let _ = writeln!(out, "Study overview for exam {}:", exam.title);
            }
            (Some(scope), None) => {
                let _ = writeln!(
                    out,
                    "Study overview (lists filtered to {scope}; card totals are vault-wide):"
                );
            }
            (None, None) => out.push_str("Study overview (vault):\n"),
        }
        let _ = writeln!(
            out,
            "- Cards: {} total, {} due, {} new, {} mature",
            study.total_cards, study.due_cards, study.new_cards, study.mature_cards
        );
        match study.retention_pct {
            Some(pct) => {
                let _ = writeln!(out, "- Retention: {pct}%");
            }
            None => out.push_str("- Retention: no reviews yet\n"),
        }

        let exams: Vec<_> = study
            .exams
            .iter()
            .filter(|candidate| match exam {
                Some(exam) => candidate.id == exam.id,
                None => filter.matches_exam(candidate),
            })
            .collect();
        if !exams.is_empty() {
            let _ = writeln!(out, "Exams ({}):", exams.len());
            for exam in &exams {
                let when = match exam.days_left {
                    days if days < 0 => format!("{} days ago", -days),
                    0 => "today".into(),
                    1 => "tomorrow".into(),
                    days => format!("in {days} days"),
                };
                let _ = write!(
                    out,
                    "- [{}] {} on {} ({when}): {} due, {} new of {} cards",
                    exam.id,
                    exam.title,
                    exam.date,
                    exam.due_cards,
                    exam.new_cards,
                    exam.total_cards
                );
                if exam.behind_pace {
                    out.push_str(". WARNING: behind pace");
                }
                if !exam.scope_paths.is_empty() {
                    let _ = write!(out, ". Scope: {}", exam.scope_paths.join(", "));
                }
                out.push('\n');
            }
        }

        let weak: Vec<_> = study
            .weak_notes
            .iter()
            .filter(|note| filter.matches_path(&note.path))
            .collect();
        if !weak.is_empty() {
            let _ = writeln!(out, "Weakest notes (most Again ratings first):");
            for note in weak.iter().take(20) {
                let _ = writeln!(
                    out,
                    "- {}: Again {} of {} reviews ({}% lapse), {} due",
                    note.path,
                    note.again_count,
                    note.total_reviews,
                    note.lapse_rate_pct,
                    note.due_cards
                );
            }
        }

        let uncovered: Vec<_> = study
            .notes_without_cards
            .iter()
            .filter(|path| filter.matches_path(path))
            .collect();
        if !uncovered.is_empty() {
            let _ = writeln!(out, "Notes without flashcards ({}):", uncovered.len());
            for path in uncovered.iter().take(50) {
                let _ = writeln!(out, "- {path}");
            }
            if uncovered.len() > 50 {
                let _ = writeln!(out, "... {} more", uncovered.len() - 50);
            }
        }
        let behind = exams.iter().filter(|exam| exam.behind_pace).count();
        let mut summary = format!(
            "Study overview: {} due, {} exams",
            study.due_cards,
            exams.len()
        );
        if behind > 0 {
            let _ = write!(summary, ", {behind} behind pace");
        }
        let outcome = Outcome::ok(out, summary);
        match scope {
            Some(scope) => outcome.detail(scope),
            None => outcome,
        }
    }

    fn existing_cards(&self, path: &str) -> Outcome {
        let trimmed = path.trim().trim_matches('/');
        let known = self.snapshot.known_paths();
        // A folder, unless the path names a note.
        let note = if trimmed.is_empty() {
            None
        } else {
            match self.snapshot.resolve_note_path(trimmed) {
                Ok(path) if self.snapshot.knows(&path) => Some(path),
                Ok(_) | Err(_) => None,
            }
        };
        let (targets, label) = match note {
            Some(note) => (vec![note.as_str().to_string()], note.as_str().to_string()),
            None => {
                let folder = if trimmed.is_empty() {
                    String::new()
                } else {
                    match checked_path(trimmed) {
                        Ok(path) => path.as_str().to_string(),
                        Err(error) => return Outcome::error(error, "Invalid path"),
                    }
                };
                let prefix = if folder.is_empty() {
                    String::new()
                } else {
                    format!("{}/", folder.to_lowercase())
                };
                let targets: Vec<String> = known
                    .iter()
                    .filter(|path| path.to_lowercase().starts_with(&prefix))
                    .cloned()
                    .collect();
                if targets.is_empty() {
                    return Outcome::error(
                        format!("No note or folder found at '{trimmed}'."),
                        "Path not found",
                    )
                    .path(folder);
                }
                (targets, folder)
            }
        };

        let mut out = String::new();
        let mut total = 0;
        let mut notes_with_cards = 0;
        let mut truncated = false;
        for target in &targets {
            let Ok(vault_path) = VaultPath::new(target) else {
                continue;
            };
            let Some(body) = self.snapshot.body_of(&vault_path) else {
                continue;
            };
            let cards = core_study::extract(&body, &vault_path);
            if cards.is_empty() {
                continue;
            }
            notes_with_cards += 1;
            total += cards.len();
            if truncated {
                continue;
            }
            let _ = writeln!(out, "{target} ({} cards):", cards.len());
            for card in &cards {
                let row = format!(
                    "- L{} {}: {} :: {}\n",
                    card.lines.start + 1,
                    card_kind(card.kind),
                    one_line(&card.front),
                    one_line(&card.back)
                );
                if out.len() + row.len() > MAX_TOOL_OUTPUT_CHARS - 400 {
                    truncated = true;
                    break;
                }
                out.push_str(&row);
            }
        }
        if total == 0 {
            let message = if targets.len() == 1 {
                format!("{label} has no flashcards. Only notes tagged #flashcards hold cards.")
            } else {
                format!(
                    "No flashcards in the {} notes under '{label}'.",
                    targets.len()
                )
            };
            return Outcome::ok(message, "No existing cards").path(label);
        }
        let mut header = format!("{total} existing cards in {notes_with_cards} notes:\n");
        if truncated {
            header.push_str("(list cut short; ask about a narrower folder or note)\n");
        }
        Outcome::ok(
            header + &out,
            format!("{total} existing cards in {notes_with_cards} notes"),
        )
        .path(label)
    }

    // ---- Proposal tools ---------------------------------------------------------------------

    fn propose_edit(&mut self, mut proposal: EditNoteProposal) -> Outcome {
        let path = match self.snapshot.resolve_note_path(&proposal.path) {
            Ok(path) => path,
            Err(error) => return Outcome::error(error, "Edit rejected: invalid path"),
        };
        let Some(body) = self.snapshot.body_of(&path) else {
            return Outcome::error(
                format!("No note found at {path}. To make a new note, use propose_create_note."),
                "Edit rejected: note not found",
            )
            .path(path.as_str());
        };
        match diff::compute_edit_diff(path.as_str(), &body, &proposal.old_text, &proposal.new_text)
        {
            Ok(note_diff) => {
                let summary = format!(
                    "Proposed edit: +{} -{} lines",
                    note_diff.added_lines, note_diff.removed_lines
                );
                let output = format!(
                    "{PROPOSAL_PENDING_OUTPUT} (edit to {path}: +{} -{} lines)",
                    note_diff.added_lines, note_diff.removed_lines
                );
                proposal.path = path.as_str().to_string();
                let rationale = proposal.rationale.clone();
                self.proposals
                    .push(ToolProposal::EditNote(proposal, note_diff));
                Outcome::ok(output, summary)
                    .path(path.as_str())
                    .detail(rationale)
            }
            Err(error) => Outcome::error(
                edit_error_hint(&error, &path, &proposal.old_text),
                format!("Edit rejected: {error}"),
            )
            .path(path.as_str()),
        }
    }

    fn propose_create(&mut self, mut proposal: CreateNoteProposal) -> Outcome {
        let existing = self.snapshot.known_paths();
        let normalized = match diff::validate_new_note_path(proposal.path.trim(), &existing) {
            Ok(path) => path,
            Err(error) => {
                let hint = match &error {
                    DiffError::AlreadyExists(_) => {
                        " Pick another name, or use propose_edit_note to change the existing note."
                    }
                    _ => " Use a vault-relative path such as Folder/Note.md.",
                };
                return Outcome::error(format!("{error}.{hint}"), "Create rejected")
                    .path(proposal.path.trim());
            }
        };
        // Files the index has not seen yet still count, on any case-sensitive disk.
        if self.snapshot.on_disk(&normalized) {
            return Outcome::error(
                format!(
                    "a note already exists at {normalized}. Pick another name, or use propose_edit_note."
                ),
                "Create rejected: note exists",
            )
            .path(normalized.as_str());
        }
        if proposal.content.trim().is_empty() {
            return Outcome::error(
                "content is empty. Write the note's full Markdown.",
                "Create rejected: empty content",
            )
            .path(normalized.as_str());
        }
        let chars = proposal.content.chars().count();
        if chars > MAX_NEW_NOTE_CHARS {
            return Outcome::error(
                format!(
                    "content is too long ({chars} characters; the limit is {MAX_NEW_NOTE_CHARS})."
                ),
                "Create rejected: too long",
            )
            .path(normalized.as_str());
        }
        proposal.path = normalized.as_str().to_string();
        let lines = proposal.content.lines().count();
        let rationale = proposal.rationale.clone();
        self.proposals.push(ToolProposal::CreateNote(proposal));
        Outcome::ok(
            format!("{PROPOSAL_PENDING_OUTPUT} (new note {normalized}, {lines} lines)"),
            format!("Proposed new note ({lines} lines)"),
        )
        .path(normalized.as_str())
        .detail(rationale)
    }

    fn propose_flashcards(&mut self, mut proposal: FlashcardsProposal) -> Outcome {
        let source = proposal.source_path.trim().to_string();
        let mut existing_fronts: BTreeSet<String> = BTreeSet::new();
        if !source.is_empty() {
            let path = match self.snapshot.resolve_note_path(&source) {
                Ok(path) => path,
                Err(error) => return Outcome::error(error, "Flashcards rejected: invalid source"),
            };
            let Some(body) = self.snapshot.body_of(&path) else {
                return Outcome::error(
                    format!("No source note found at {path}."),
                    "Flashcards rejected: source not found",
                )
                .path(path.as_str());
            };
            existing_fronts = core_study::extract(&body, &path)
                .iter()
                .map(|card| fold_text(&card.front))
                .collect();
            proposal.source_path = path.as_str().to_string();
        }

        let invalid = proposal.skipped;
        let mut duplicates = 0;
        let mut seen = existing_fronts;
        proposal.cards.retain(|card| {
            let key = fold_text(&suggested_front(card));
            if key.is_empty() || seen.insert(key) {
                true
            } else {
                duplicates += 1;
                false
            }
        });
        proposal.skipped = invalid + duplicates;
        let note_path = (!proposal.source_path.is_empty()).then(|| proposal.source_path.clone());

        if proposal.cards.is_empty() {
            let mut message = String::from("No cards were proposed.");
            if invalid > 0 {
                let _ = write!(
                    message,
                    " {invalid} cards were invalid: single_line cards need a one-line question and answer, multiline cards need no blank lines, and cloze markdown needs exactly one ==blank== on one line."
                );
            }
            if duplicates > 0 {
                let _ = write!(
                    message,
                    " {duplicates} cards repeat cards that already exist; call get_existing_cards and propose different ones."
                );
            }
            let outcome = Outcome::error(message, "Flashcards rejected: no valid cards");
            return match note_path {
                Some(path) => outcome.path(path),
                None => outcome,
            };
        }

        let kept = proposal.cards.len();
        let mut output = format!("{PROPOSAL_PENDING_OUTPUT} ({kept} cards proposed");
        if invalid > 0 {
            let _ = write!(output, "; {invalid} invalid cards were dropped");
        }
        if duplicates > 0 {
            let _ = write!(
                output,
                "; {duplicates} duplicates of existing cards were dropped"
            );
        }
        output.push(')');
        self.proposals.push(ToolProposal::Flashcards(proposal));
        let outcome = Outcome::ok(
            output,
            format!("Proposed {kept} flashcards ({invalid} invalid, {duplicates} duplicate)"),
        );
        match note_path {
            Some(path) => outcome.path(path),
            None => outcome,
        }
    }

    fn propose_quiz(&mut self, mut proposal: QuizQuestionProposal) -> Outcome {
        if proposal.question.trim().is_empty() {
            return Outcome::error(
                "question is empty. Ask one concrete question.",
                "Quiz rejected: empty question",
            );
        }
        let mut unknown = Vec::new();
        let mut sources = Vec::new();
        for source in std::mem::take(&mut proposal.source_paths) {
            match self.snapshot.resolve_note_path(&source) {
                Ok(path) if self.snapshot.knows(&path) => {
                    let path = path.as_str().to_string();
                    if !sources.contains(&path) {
                        sources.push(path);
                    }
                }
                _ => unknown.push(source),
            }
        }
        proposal.source_paths = sources;
        proposal.hints.retain(|hint| !hint.trim().is_empty());
        proposal
            .rubric_points
            .retain(|point| !point.trim().is_empty());
        let hints = proposal.hints.len();
        let points = proposal.rubric_points.len();
        let first_source = proposal.source_paths.first().cloned();
        self.proposals.push(ToolProposal::QuizQuestion(proposal));
        let mut output = format!(
            "Question shown to the student with {hints} hints. Wait for their answer, then grade it with grade_student_answer."
        );
        if !unknown.is_empty() {
            let _ = write!(
                output,
                " {} source paths were not found and were dropped.",
                unknown.len()
            );
        }
        let outcome = Outcome::ok(
            output,
            format!("Asked a quiz question ({hints} hints, {points} rubric points)"),
        );
        match first_source {
            Some(path) => outcome.path(path),
            None => outcome,
        }
    }

    fn grade(&mut self, proposal: StudentGradeProposal) -> Outcome {
        let level = match proposal.score_level {
            GradeLevel::Excellent => "excellent",
            GradeLevel::Good => "good",
            GradeLevel::Partial => "partial",
            GradeLevel::Insufficient => "insufficient",
        };
        let cards = proposal.suggested_cards.len();
        let skipped = proposal.skipped_cards;
        let gaps = proposal.gaps.len();
        self.proposals.push(ToolProposal::StudentGrade(proposal));
        let mut output =
            format!("Grade shown to the student ({level}, {gaps} gaps, {cards} suggested cards).");
        if skipped > 0 {
            let _ = write!(output, " {skipped} invalid suggested cards were dropped.");
        }
        Outcome::ok(output, format!("Graded the answer: {level}"))
    }
}

impl ToolExecutor for VaultToolExecutor {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    async fn execute(&mut self, call: &ToolCall) -> ToolResult {
        let shown_name = clip(&call.name, 64);
        if self.is_cancelled() {
            return self.finish(call, shown_name, Outcome::error("Cancelled.", "Cancelled"));
        }
        let Some(tool) = AgentToolName::parse(&call.name) else {
            let known: Vec<&str> = AgentToolName::ALL
                .iter()
                .map(|tool| tool.as_str())
                .collect();
            return self.finish(
                call,
                shown_name,
                Outcome::error(
                    format!("Unknown tool. Available tools: {}.", known.join(", ")),
                    "Unknown tool",
                ),
            );
        };
        let name = tool.as_str().to_string();
        if tool.is_read() && !self.snapshot.allow_vault_reads {
            return self.finish(
                call,
                name,
                Outcome::error(VAULT_READS_DISABLED_OUTPUT, "Vault reads are disabled"),
            );
        }
        let parsed = match AgentToolCall::parse(call) {
            Ok(parsed) => parsed,
            Err(_) => {
                return self.finish(
                    call,
                    name.clone(),
                    Outcome::error(
                        format!(
                            "Invalid arguments for {name}. Send a JSON object that matches the tool's schema."
                        ),
                        "Invalid arguments",
                    ),
                );
            }
        };
        let outcome = self.run(parsed);
        self.finish(call, name, outcome)
    }
}

/// Filters study lists by an exam, a `#tag`, or a folder/note path prefix.
struct Scope<'a> {
    kind: ScopeKind<'a>,
    index: &'a Index,
}

enum ScopeKind<'a> {
    All,
    Paths(&'a [String]),
    Tag(String),
    Prefix(String),
}

impl<'a> Scope<'a> {
    fn new(scope: Option<&str>, exam: Option<&'a StudyExamSnapshot>, index: &'a Index) -> Self {
        let kind = match (scope, exam) {
            (_, Some(exam)) if !exam.scope_paths.is_empty() => ScopeKind::Paths(&exam.scope_paths),
            (_, Some(_)) | (None, None) => ScopeKind::All,
            (Some(scope), None) => match scope.strip_prefix('#') {
                Some(tag) => ScopeKind::Tag(core_index::canonical_tag(tag)),
                None => ScopeKind::Prefix(scope.trim_matches('/').to_lowercase()),
            },
        };
        Self { kind, index }
    }

    fn matches_path(&self, path: &str) -> bool {
        match &self.kind {
            ScopeKind::All => true,
            ScopeKind::Paths(paths) => paths
                .iter()
                .any(|scope| path_in_scope(path, &scope.trim_matches('/').to_lowercase())),
            ScopeKind::Prefix(prefix) => path_in_scope(path, prefix),
            ScopeKind::Tag(tag) => VaultPath::new(path)
                .ok()
                .and_then(|path| self.index.note(&path).cloned())
                .is_some_and(|note| {
                    note.tags.iter().any(|note_tag| {
                        let note_tag = core_index::canonical_tag(note_tag);
                        note_tag == *tag || note_tag.starts_with(&format!("{tag}/"))
                    })
                }),
        }
    }

    fn matches_exam(&self, exam: &StudyExamSnapshot) -> bool {
        match &self.kind {
            ScopeKind::All => true,
            _ => exam.scope_paths.iter().any(|path| {
                self.matches_path(path)
                    || matches!(&self.kind, ScopeKind::Prefix(prefix)
                        if path_in_scope(prefix, &path.trim_matches('/').to_lowercase()))
            }),
        }
    }
}

/// Whether `path` is `scope` or lies under it, case-insensitively. An empty scope is the vault.
fn path_in_scope(path: &str, scope: &str) -> bool {
    let path = path.to_lowercase();
    scope.is_empty() || path == scope || path.starts_with(&format!("{scope}/"))
}

/// Validates a model-supplied vault path and rejects hidden folders such as `.app/`.
fn checked_path(path: &str) -> Result<VaultPath, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("The path is empty.".into());
    }
    if trimmed.split(['/', '\\']).any(|segment| segment == "..") {
        return Err("Paths cannot contain '..'.".into());
    }
    let path = VaultPath::new(trimmed.trim_start_matches('/')).map_err(|_| {
        "Invalid vault path. Use a vault-relative path such as Folder/Note.md.".to_string()
    })?;
    if is_hidden(&path) {
        return Err("Hidden and app folders such as .app/ are not readable.".into());
    }
    Ok(path)
}

fn is_hidden(path: &VaultPath) -> bool {
    path.as_str()
        .split('/')
        .any(|segment| segment.starts_with('.'))
}

/// The canonical file for `path` under `root`, if it is a regular Markdown file that stays
/// inside the vault and outside hidden folders after symlinks are resolved.
fn disk_file(root: &Path, path: &VaultPath) -> Option<PathBuf> {
    if is_hidden(path) || !path.is_markdown() {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let full = root.join(path.as_str()).canonicalize().ok()?;
    let relative = full.strip_prefix(&root).ok()?;
    let hidden = relative
        .components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with('.'));
    if hidden || !full.is_file() {
        return None;
    }
    Some(full)
}

fn read_from_disk(root: &Path, path: &VaultPath) -> Result<String, String> {
    let file = disk_file(root, path).ok_or_else(|| format!("No note found at {path}."))?;
    let size = std::fs::metadata(&file)
        .map_err(|_| format!("Could not read {path}."))?
        .len();
    if size > MAX_DISK_NOTE_BYTES {
        return Err(format!("{path} is too large to read."));
    }
    std::fs::read_to_string(&file).map_err(|_| format!("Could not read {path}."))
}

fn edit_error_hint(error: &DiffError, path: &VaultPath, old_text: &str) -> String {
    match error {
        DiffError::EmptyOldText => "old_text is empty. Copy a short passage next to where the change goes into old_text and repeat it in new_text with your addition; for a new note use propose_create_note.".into(),
        DiffError::NoChange => "old_text and new_text are identical, so nothing would change.".into(),
        DiffError::NotFound => {
            let mut hint = format!(
                "old_text was not found in {path}. Call read_note and copy the passage exactly, including spaces and punctuation."
            );
            if looks_line_numbered(old_text) {
                hint.push_str(" Do not include the line-number prefixes (such as '   12| ') that read_note adds.");
            }
            hint
        }
        DiffError::Ambiguous { matches } => format!(
            "old_text matches {matches} places in {path}. Include more surrounding text so it matches exactly one place."
        ),
        DiffError::InvalidPath(_) | DiffError::AlreadyExists(_) => format!("{error}."),
    }
}

fn looks_line_numbered(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        line.split_once('|').is_some_and(|(number, _)| {
            !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
        })
    })
}

/// The front of a suggested card, as the study parser reads it.
fn suggested_front(card: &core_ai::SuggestedFlashcard) -> String {
    let Ok(note) = VaultPath::new("AI suggestion.md") else {
        return card.question.clone();
    };
    let source = format!("#flashcards\n\n{}\n", card.markdown);
    core_study::extract(&source, &note)
        .into_iter()
        .next()
        .map_or_else(|| card.question.clone(), |parsed| parsed.front)
}

/// Lowercased text with collapsed whitespace, for duplicate checks.
fn fold_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn card_kind(kind: core_study::CardKind) -> &'static str {
    match kind {
        core_study::CardKind::Line => "single_line",
        core_study::CardKind::Reversed => "reversed",
        core_study::CardKind::Multiline => "multiline",
        core_study::CardKind::Cloze => "cloze",
        core_study::CardKind::Heading => "heading",
    }
}

fn one_line(text: &str) -> String {
    clip(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        MAX_CARD_FIELD_CHARS,
    )
}

/// At most `max` characters, with an ellipsis when cut.
fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text.to_string(),
    }
}

fn cap_output(output: String) -> String {
    match output.char_indices().nth(MAX_TOOL_OUTPUT_CHARS) {
        Some((cut, _)) => format!(
            "{}\n... [output cut at {MAX_TOOL_OUTPUT_CHARS} characters; narrow the request]",
            &output[..cut]
        ),
        None => output,
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll};

    use super::*;

    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut cx = Context::from_waker(std::task::Waker::noop());
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
        }
    }

    fn path(path: &str) -> VaultPath {
        VaultPath::new(path).unwrap()
    }

    fn index() -> Index {
        Index::from_sources(vec![
            (
                path("Biology/Cells.md"),
                "# Cells\n\nThe mitochondria is the powerhouse.\nSee [[Energy]] and [[Missing]].\n#biology\n".into(),
            ),
            (
                path("Biology/Energy.md"),
                "# Energy\n\nATP stores energy. Back to [[Cells]].\n#biology/energy\n".into(),
            ),
            (
                path("Biology/Deck.md"),
                "#flashcards\n\nWhat is ATP? :: Adenosine triphosphate\nThe cell has a ==nucleus==\n".into(),
            ),
            (path("History.md"), "# History\n\nRome fell.\n#history\n".into()),
        ])
    }

    fn snapshot() -> VaultSnapshot {
        VaultSnapshot::new(Arc::new(index()))
    }

    fn executor(snapshot: VaultSnapshot) -> VaultToolExecutor {
        VaultToolExecutor::new(snapshot, Arc::new(AtomicBool::new(false)))
    }

    fn call(name: &str, arguments: &str) -> ToolCall {
        ToolCall {
            call_id: format!("call-{name}"),
            name: name.into(),
            arguments: arguments.into(),
        }
    }

    fn run(executor: &mut VaultToolExecutor, name: &str, arguments: &str) -> ToolResult {
        let result = block_on(executor.execute(&call(name, arguments)));
        assert_eq!(result.call_id, format!("call-{name}"));
        result
    }

    #[test]
    fn search_vault_returns_paths_and_snippets() {
        let mut tools = executor(snapshot());
        let result = run(&mut tools, "search_vault", r#"{"query":"mitochondria"}"#);
        assert!(!result.is_error, "{}", result.output);
        assert!(result.output.contains("Biology/Cells.md"));
        assert!(result.output.contains("L3:"));
        let trace = tools.drain_traces().pop().unwrap();
        assert_eq!(trace.name, "search_vault");
        assert!(!trace.summary.contains("mitochondria"));
        assert_eq!(trace.detail.as_deref(), Some("mitochondria"));
        assert_eq!(trace.char_count, result.output.chars().count());
    }

    #[test]
    fn search_vault_reports_bad_queries() {
        let mut tools = executor(snapshot());
        let result = run(&mut tools, "search_vault", r#"{"query":"\"open"}"#);
        assert!(result.is_error);
        assert!(result.output.contains("Invalid search query"));
    }

    #[test]
    fn read_note_numbers_lines_and_pages() {
        let mut tools = executor(snapshot());
        let result = run(
            &mut tools,
            "read_note",
            r#"{"path":"Biology/Cells.md","start_line":3,"max_lines":1}"#,
        );
        assert!(!result.is_error, "{}", result.output);
        assert!(
            result
                .output
                .contains("    3| The mitochondria is the powerhouse.")
        );
        assert!(!result.output.contains("    4|"));
        assert!(result.output.contains("start_line=4"));
        let trace = tools.drain_traces().pop().unwrap();
        assert_eq!(trace.note_path.as_deref(), Some("Biology/Cells.md"));
        assert!(!trace.summary.contains("mitochondria"));
    }

    #[test]
    fn read_note_resolves_case_and_missing_extension() {
        let mut tools = executor(snapshot());
        let result = run(&mut tools, "read_note", r#"{"path":"biology/cells"}"#);
        assert!(!result.is_error, "{}", result.output);
        assert!(result.output.starts_with("Biology/Cells.md"));
    }

    #[test]
    fn read_note_past_end_and_missing_note_are_errors() {
        let mut tools = executor(snapshot());
        let past = run(
            &mut tools,
            "read_note",
            r#"{"path":"History.md","start_line":99}"#,
        );
        assert!(past.is_error);
        let missing = run(&mut tools, "read_note", r#"{"path":"Nope.md"}"#);
        assert!(missing.is_error);
        assert!(missing.output.contains("No note found"));
    }

    #[test]
    fn dirty_buffer_overrides_index_for_reads_search_and_edits() {
        let mut snapshot = snapshot();
        snapshot.dirty_notes.insert(
            "History.md".into(),
            "# History\n\nCarthage was destroyed.\n".into(),
        );
        let mut tools = executor(snapshot);
        let read = run(&mut tools, "read_note", r#"{"path":"History.md"}"#);
        assert!(read.output.contains("Carthage"));
        assert!(!read.output.contains("Rome"));
        assert!(read.output.contains("unsaved edits"));

        let search = run(&mut tools, "search_vault", r#"{"query":"carthage"}"#);
        assert!(search.output.contains("History.md"), "{}", search.output);

        let stale = run(
            &mut tools,
            "propose_edit_note",
            r#"{"path":"History.md","old_text":"Rome fell.","new_text":"x","rationale":"r"}"#,
        );
        assert!(stale.is_error);
        let fresh = run(
            &mut tools,
            "propose_edit_note",
            r#"{"path":"History.md","old_text":"Carthage","new_text":"Carthago","rationale":"Latin"}"#,
        );
        assert!(!fresh.is_error, "{}", fresh.output);
    }

    #[test]
    fn path_traversal_and_hidden_folders_are_rejected() {
        let mut snapshot = snapshot();
        snapshot
            .note_bodies
            .insert(".app/settings.md".into(), "secret".into());
        let mut tools = executor(snapshot);
        for args in [
            r#"{"path":"../etc/passwd.md"}"#,
            r#"{"path":"Biology/../../x.md"}"#,
            r#"{"path":".app/settings.md"}"#,
            r#"{"path":".git/config"}"#,
        ] {
            let result = run(&mut tools, "read_note", args);
            assert!(result.is_error, "{args} should fail");
            assert!(!result.output.contains("secret"));
        }
        let list = run(&mut tools, "list_folder", r#"{"path":".app"}"#);
        assert!(list.is_error);
        let root = run(&mut tools, "list_folder", r#"{"path":"","recursive":true}"#);
        assert!(!root.output.contains(".app"));
    }

    #[test]
    fn disk_reads_stay_inside_the_vault() {
        let base = std::env::temp_dir().join(format!(
            "margen-ai-tools-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let root = base.join("vault");
        std::fs::create_dir_all(root.join("Notes")).unwrap();
        std::fs::create_dir_all(root.join(".app")).unwrap();
        std::fs::write(root.join("Notes/Disk.md"), "from disk\n").unwrap();
        std::fs::write(root.join(".app/Secret.md"), "secret\n").unwrap();
        std::fs::write(base.join("Outside.md"), "outside\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("Outside.md"), root.join("Notes/Link.md")).unwrap();

        let mut snapshot = VaultSnapshot::new(Arc::new(Index::new()));
        snapshot.vault_root = Some(root);
        assert_eq!(
            snapshot.read_note_body("Notes/Disk.md").unwrap(),
            "from disk\n"
        );
        assert!(snapshot.read_note_body(".app/Secret.md").is_err());
        assert!(snapshot.read_note_body("../Outside.md").is_err());
        #[cfg(unix)]
        assert!(snapshot.read_note_body("Notes/Link.md").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn list_folder_root_and_recursive() {
        let mut tools = executor(snapshot());
        let root = run(&mut tools, "list_folder", "{}");
        assert!(!root.is_error, "{}", root.output);
        assert!(root.output.contains("- Biology/ (3 notes)"));
        assert!(root.output.contains("- History.md"));
        assert!(!root.output.contains("Cells.md"));

        let nested = run(
            &mut tools,
            "list_folder",
            r#"{"path":"Biology","recursive":true}"#,
        );
        assert!(nested.output.contains("Biology/Cells.md"));
        assert!(!nested.output.contains("History.md"));

        let missing = run(&mut tools, "list_folder", r#"{"path":"Nowhere"}"#);
        assert!(missing.is_error);
    }

    #[test]
    fn get_links_lists_backlinks_outgoing_and_unresolved() {
        let mut tools = executor(snapshot());
        let result = run(&mut tools, "get_links", r#"{"path":"Biology/Cells.md"}"#);
        assert!(!result.is_error, "{}", result.output);
        assert!(result.output.contains("Backlinks (1)"));
        assert!(result.output.contains("- Biology/Energy.md L3:"));
        assert!(result.output.contains("[[Energy]] -> Biology/Energy.md"));
        assert!(
            result
                .output
                .contains("Unresolved links (1):\n- [[Missing]]")
        );
    }

    #[test]
    fn list_tags_counts_and_filters_by_prefix() {
        let mut tools = executor(snapshot());
        let all = run(&mut tools, "list_tags", "{}");
        assert!(all.output.contains("#biology (2)"), "{}", all.output);
        assert!(all.output.contains("#history (1)"));
        let filtered = run(&mut tools, "list_tags", r##"{"prefix":"#bio"}"##);
        assert!(filtered.output.contains("#biology/energy (1)"));
        assert!(!filtered.output.contains("#history"));
    }

    fn study() -> StudySnapshot {
        StudySnapshot {
            due_cards: 12,
            new_cards: 5,
            mature_cards: 30,
            total_cards: 47,
            retention_pct: Some(88),
            weak_notes: vec![
                WeakNoteStat {
                    path: "Biology/Deck.md".into(),
                    again_count: 7,
                    total_reviews: 20,
                    lapse_rate_pct: 35,
                    due_cards: 4,
                },
                WeakNoteStat {
                    path: "History.md".into(),
                    again_count: 2,
                    total_reviews: 10,
                    lapse_rate_pct: 20,
                    due_cards: 1,
                },
            ],
            exams: vec![StudyExamSnapshot {
                id: "bio-final".into(),
                title: "Biology final".into(),
                date: "2026-12-20".into(),
                days_left: 13,
                due_cards: 8,
                new_cards: 3,
                total_cards: 25,
                behind_pace: true,
                scope_paths: vec!["Biology".into()],
            }],
            notes_without_cards: vec!["Biology/Cells.md".into(), "History.md".into()],
        }
    }

    #[test]
    fn study_overview_summarizes_and_scopes() {
        let mut snapshot = snapshot();
        snapshot.study = study();
        let mut tools = executor(snapshot);
        let all = run(&mut tools, "get_study_overview", "{}");
        assert!(all.output.contains("47 total, 12 due, 5 new, 30 mature"));
        assert!(all.output.contains("Retention: 88%"));
        assert!(all.output.contains("behind pace"));
        assert!(all.output.contains("Biology/Deck.md: Again 7 of 20"));

        let exam = run(&mut tools, "get_study_overview", r#"{"scope":"bio-final"}"#);
        assert!(exam.output.contains("exam Biology final"));
        assert!(!exam.output.contains("History.md"));

        let tag = run(
            &mut tools,
            "get_study_overview",
            r##"{"scope":"#history"}"##,
        );
        assert!(tag.output.contains("History.md"));
        assert!(!tag.output.contains("Biology/Deck.md:"));
        assert!(!tag.output.contains("Biology final"));
    }

    #[test]
    fn study_overview_without_data() {
        let mut tools = executor(snapshot());
        let result = run(&mut tools, "get_study_overview", "{}");
        assert!(!result.is_error);
        assert!(result.output.contains("No study data"));
    }

    #[test]
    fn existing_cards_for_note_and_folder() {
        let mut tools = executor(snapshot());
        let note = run(
            &mut tools,
            "get_existing_cards",
            r#"{"path":"Biology/Deck.md"}"#,
        );
        assert!(
            note.output
                .contains("What is ATP? :: Adenosine triphosphate"),
            "{}",
            note.output
        );
        assert!(note.output.contains("cloze"));
        let folder = run(&mut tools, "get_existing_cards", r#"{"path":"Biology"}"#);
        assert!(
            folder.output.contains("2 existing cards in 1 notes"),
            "{}",
            folder.output
        );
        let none = run(&mut tools, "get_existing_cards", r#"{"path":"History.md"}"#);
        assert!(none.output.contains("no flashcards"));
    }

    #[test]
    fn read_tools_respect_disabled_vault_reads() {
        let mut snapshot = snapshot();
        snapshot.allow_vault_reads = false;
        let mut tools = executor(snapshot);
        for name in [
            "search_vault",
            "read_note",
            "list_folder",
            "get_links",
            "list_tags",
            "get_study_overview",
            "get_existing_cards",
        ] {
            let result = run(&mut tools, name, r#"{"path":"History.md","query":"x"}"#);
            assert!(result.is_error);
            assert_eq!(result.output, VAULT_READS_DISABLED_OUTPUT);
        }
        let traces = tools.drain_traces();
        assert_eq!(traces.len(), 7);
        assert!(traces.iter().all(|trace| trace.is_error));
        // Proposal tools still work.
        let edit = run(
            &mut tools,
            "propose_edit_note",
            r#"{"path":"History.md","old_text":"Rome fell.","new_text":"Rome fell in 476.","rationale":"date"}"#,
        );
        assert!(!edit.is_error, "{}", edit.output);
    }

    #[test]
    fn propose_edit_records_diff_without_writing() {
        let mut tools = executor(snapshot());
        let result = run(
            &mut tools,
            "propose_edit_note",
            r#"{"path":"history.md","old_text":"Rome fell.","new_text":"Rome fell in 476.","rationale":"Add the date"}"#,
        );
        assert!(!result.is_error, "{}", result.output);
        assert!(result.output.starts_with(PROPOSAL_PENDING_OUTPUT));
        let proposals = tools.drain_proposals();
        assert_eq!(proposals.len(), 1);
        let ToolProposal::EditNote(proposal, diff) = &proposals[0] else {
            panic!("expected an edit proposal");
        };
        assert_eq!(proposal.path, "History.md");
        assert_eq!((diff.added_lines, diff.removed_lines), (1, 1));
        // The index is untouched.
        assert!(
            tools
                .snapshot()
                .read_note_body("History.md")
                .unwrap()
                .contains("Rome fell.\n")
        );
        assert!(tools.drain_proposals().is_empty());
    }

    #[test]
    fn propose_edit_gives_actionable_errors() {
        let mut tools = executor(snapshot());
        let missing = run(
            &mut tools,
            "propose_edit_note",
            r#"{"path":"History.md","old_text":"    3| Rome fell!","new_text":"x","rationale":"r"}"#,
        );
        assert!(missing.is_error);
        assert!(missing.output.contains("read_note"));
        assert!(missing.output.contains("line-number prefixes"));

        let ambiguous = run(
            &mut tools,
            "propose_edit_note",
            r#"{"path":"Biology/Cells.md","old_text":"]]","new_text":"]] ","rationale":"r"}"#,
        );
        assert!(ambiguous.is_error);
        assert!(ambiguous.output.contains("matches"));

        let empty = run(
            &mut tools,
            "propose_edit_note",
            r#"{"path":"History.md","old_text":"","new_text":"x","rationale":"r"}"#,
        );
        assert!(empty.output.contains("old_text is empty"));

        let nothing = run(
            &mut tools,
            "propose_edit_note",
            r#"{"path":"New.md","old_text":"a","new_text":"b","rationale":"r"}"#,
        );
        assert!(nothing.output.contains("propose_create_note"));
        assert!(tools.drain_proposals().is_empty());
        let traces = tools.drain_traces();
        assert!(traces.iter().all(|trace| trace.is_error));
        assert!(traces.iter().all(|trace| !trace.summary.contains("Rome")));
    }

    #[test]
    fn propose_create_validates_path() {
        let mut tools = executor(snapshot());
        let ok = run(
            &mut tools,
            "propose_create_note",
            r##"{"path":"Biology/Ribosomes.md","content":"# Ribosomes\n","rationale":"r"}"##,
        );
        assert!(!ok.is_error, "{}", ok.output);
        let exists = run(
            &mut tools,
            "propose_create_note",
            r#"{"path":"biology/cells.md","content":"x","rationale":"r"}"#,
        );
        assert!(exists.is_error);
        assert!(exists.output.contains("already exists"));
        for bad in [".app/x.md", "../x.md", "x.txt", "/abs.md"] {
            let args = format!(r#"{{"path":"{bad}","content":"x","rationale":"r"}}"#);
            assert!(
                run(&mut tools, "propose_create_note", &args).is_error,
                "{bad}"
            );
        }
        let empty = run(
            &mut tools,
            "propose_create_note",
            r#"{"path":"Empty.md","content":"  ","rationale":"r"}"#,
        );
        assert!(empty.is_error);
        let proposals = tools.drain_proposals();
        assert_eq!(proposals.len(), 1);
        assert!(
            matches!(&proposals[0], ToolProposal::CreateNote(p) if p.path == "Biology/Ribosomes.md")
        );
    }

    #[test]
    fn propose_flashcards_drops_invalid_and_duplicate_cards() {
        let mut tools = executor(snapshot());
        let args = r#"{"source_path":"Biology/Deck.md","cards":[
            {"kind":"single_line","question":"What is ATP?","answer":"Energy currency","markdown":""},
            {"kind":"single_line","question":"What is ADP?","answer":"Adenosine diphosphate","markdown":""},
            {"kind":"single_line","question":"What is ADP?","answer":"Again","markdown":""},
            {"kind":"cloze","question":"q","answer":"a","markdown":"no blank here"}
        ]}"#;
        let result = run(&mut tools, "propose_flashcards", args);
        assert!(!result.is_error, "{}", result.output);
        assert!(result.output.contains("1 cards proposed"));
        let proposals = tools.drain_proposals();
        let ToolProposal::Flashcards(proposal) = &proposals[0] else {
            panic!("expected flashcards");
        };
        assert_eq!(proposal.cards.len(), 1);
        assert_eq!(proposal.cards[0].question, "What is ADP?");
        assert_eq!(proposal.skipped, 3);

        let none = run(
            &mut tools,
            "propose_flashcards",
            r#"{"source_path":"Biology/Deck.md","cards":[{"kind":"cloze","question":"q","answer":"a","markdown":"none"}]}"#,
        );
        assert!(none.is_error);
        assert!(tools.drain_proposals().is_empty());
    }

    #[test]
    fn propose_quiz_question_keeps_known_sources() {
        let mut tools = executor(snapshot());
        let result = run(
            &mut tools,
            "propose_quiz_question",
            r#"{"question":"Why is ATP important?","source_paths":["Biology/Energy.md","Ghost.md"],"hints":["Think energy",""],"rubric_points":["Stores energy"]}"#,
        );
        assert!(!result.is_error, "{}", result.output);
        assert!(result.output.contains("1 source paths were not found"));
        let proposals = tools.drain_proposals();
        let ToolProposal::QuizQuestion(quiz) = &proposals[0] else {
            panic!("expected a quiz");
        };
        assert_eq!(quiz.source_paths, ["Biology/Energy.md"]);
        assert_eq!(quiz.hints.len(), 1);

        let empty = run(
            &mut tools,
            "propose_quiz_question",
            r#"{"question":" ","source_paths":[],"hints":[],"rubric_points":[]}"#,
        );
        assert!(empty.is_error);
    }

    #[test]
    fn grade_student_answer_records_rubric() {
        let mut tools = executor(snapshot());
        let result = run(
            &mut tools,
            "grade_student_answer",
            r#"{"score_level":"partial","strengths":["Named ATP"],"gaps":["Missed hydrolysis"],"citations":["[[Energy]]"],"suggested_cards":[{"kind":"single_line","question":"What releases ATP energy?","answer":"Hydrolysis","markdown":""}]}"#,
        );
        assert!(!result.is_error, "{}", result.output);
        assert!(result.output.contains("partial"));
        let proposals = tools.drain_proposals();
        let ToolProposal::StudentGrade(grade) = &proposals[0] else {
            panic!("expected a grade");
        };
        assert_eq!(grade.score_level, GradeLevel::Partial);
        assert_eq!(grade.suggested_cards.len(), 1);
    }

    #[test]
    fn unknown_tools_invalid_arguments_and_cancellation() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut tools = VaultToolExecutor::new(snapshot(), cancelled.clone());
        let unknown = block_on(tools.execute(&call("delete_vault", "{}")));
        assert!(unknown.is_error);
        assert!(unknown.output.contains("search_vault"));
        let invalid = block_on(tools.execute(&call("read_note", "{\"nope\":1}")));
        assert!(invalid.is_error);
        assert!(invalid.output.contains("Invalid arguments"));
        assert!(!tools.is_cancelled());
        cancelled.store(true, Ordering::Relaxed);
        assert!(tools.is_cancelled());
        let result = block_on(tools.execute(&call("list_tags", "{}")));
        assert!(result.is_error);
        assert_eq!(tools.drain_traces().len(), 3);
    }

    #[test]
    fn outputs_are_capped() {
        let long: String = (0..5000).map(|n| format!("line number {n}\n")).collect();
        let mut snapshot = snapshot();
        snapshot.dirty_notes.insert("Long.md".into(), long);
        let mut tools = executor(snapshot);
        let result = run(
            &mut tools,
            "read_note",
            r#"{"path":"Long.md","max_lines":400}"#,
        );
        assert!(result.output.chars().count() <= MAX_TOOL_OUTPUT_CHARS + 200);
        assert!(result.output.contains("start_line="));
        let capped = cap_output("x".repeat(MAX_TOOL_OUTPUT_CHARS + 10));
        assert!(capped.contains("output cut"));
    }
}
