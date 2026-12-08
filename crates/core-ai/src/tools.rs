//! The agent's tool catalog: names, JSON Schemas, typed arguments and proposal payloads.
//!
//! Read tools run against a vault snapshot in the app. Proposal tools never write: the app
//! validates them and shows a card the user must confirm.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{AiError, SuggestedFlashcard, ToolCall, ToolDefinition, parse_flashcard_values};

/// What a proposal tool returns to the model. The app shows the proposal; nothing is applied.
pub const PROPOSAL_PENDING_OUTPUT: &str = "Proposal shown to the user for review. It has not been applied; do not assume it was accepted. Continue or finish your answer.";

/// Output for read tools when the user disabled vault reads.
pub const VAULT_READS_DISABLED_OUTPUT: &str =
    "Vault reads are disabled in Settings. Answer from the supplied context only.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentToolName {
    SearchVault,
    ReadNote,
    ListFolder,
    GetLinks,
    ListTags,
    GetStudyOverview,
    GetExistingCards,
    ProposeEditNote,
    ProposeCreateNote,
    ProposeFlashcards,
    ProposeQuizQuestion,
    GradeStudentAnswer,
}

impl AgentToolName {
    pub const ALL: [Self; 12] = [
        Self::SearchVault,
        Self::ReadNote,
        Self::ListFolder,
        Self::GetLinks,
        Self::ListTags,
        Self::GetStudyOverview,
        Self::GetExistingCards,
        Self::ProposeEditNote,
        Self::ProposeCreateNote,
        Self::ProposeFlashcards,
        Self::ProposeQuizQuestion,
        Self::GradeStudentAnswer,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SearchVault => "search_vault",
            Self::ReadNote => "read_note",
            Self::ListFolder => "list_folder",
            Self::GetLinks => "get_links",
            Self::ListTags => "list_tags",
            Self::GetStudyOverview => "get_study_overview",
            Self::GetExistingCards => "get_existing_cards",
            Self::ProposeEditNote => "propose_edit_note",
            Self::ProposeCreateNote => "propose_create_note",
            Self::ProposeFlashcards => "propose_flashcards",
            Self::ProposeQuizQuestion => "propose_quiz_question",
            Self::GradeStudentAnswer => "grade_student_answer",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.as_str() == name)
    }

    /// Read tools inspect the vault; the others only produce proposals for the user.
    pub fn is_read(self) -> bool {
        matches!(
            self,
            Self::SearchVault
                | Self::ReadNote
                | Self::ListFolder
                | Self::GetLinks
                | Self::ListTags
                | Self::GetStudyOverview
                | Self::GetExistingCards
        )
    }

    pub fn is_proposal(self) -> bool {
        !self.is_read()
    }

    pub fn definition(self) -> ToolDefinition {
        let (description, parameters) = match self {
            Self::SearchVault => (
                "Full-text search across the user's vault. Supports the app's search operators (for example tag:#x, path:folder, \"exact phrase\"). Returns matching note paths with short snippets.",
                object(
                    json!({
                        "query": { "type": "string", "description": "Search text or operators." },
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_SEARCH_LIMIT, "description": "Maximum results (default 10)." }
                    }),
                    &["query"],
                ),
            ),
            Self::ReadNote => (
                "Read a note's Markdown with line numbers. Use start_line and max_lines to page through long notes. Unsaved edits are included.",
                object(
                    json!({
                        "path": { "type": "string", "description": "Vault-relative path, such as Folder/Note.md." },
                        "start_line": { "type": "integer", "minimum": 1, "description": "First line to return (1-based, default 1)." },
                        "max_lines": { "type": "integer", "minimum": 1, "maximum": MAX_READ_LINES, "description": "Lines to return (default 200)." }
                    }),
                    &["path"],
                ),
            ),
            Self::ListFolder => (
                "List notes and subfolders in a vault folder. Use an empty path for the vault root.",
                object(
                    json!({
                        "path": { "type": "string", "description": "Vault-relative folder; empty for the root." },
                        "recursive": { "type": "boolean", "description": "Include nested folders (default false)." }
                    }),
                    &[],
                ),
            ),
            Self::GetLinks => (
                "Get a note's backlinks with snippets, its outgoing links, and its unresolved links.",
                object(
                    json!({ "path": { "type": "string", "description": "Vault-relative note path." } }),
                    &["path"],
                ),
            ),
            Self::ListTags => (
                "List the vault's tags with how many notes use each.",
                object(
                    json!({ "prefix": { "type": "string", "description": "Only tags starting with this prefix, such as #biology." } }),
                    &[],
                ),
            ),
            Self::GetStudyOverview => (
                "Spaced-repetition status: due, new and mature cards, retention, most-failed notes and cards, upcoming exams with pace warnings, and notes without flashcards.",
                object(
                    json!({ "scope": { "type": "string", "description": "Optional exam id, folder, note path or #tag to focus on." } }),
                    &[],
                ),
            ),
            Self::GetExistingCards => (
                "List the flashcards that already exist in a note or folder, to avoid suggesting duplicates.",
                object(
                    json!({ "path": { "type": "string", "description": "Vault-relative note or folder path." } }),
                    &["path"],
                ),
            ),
            Self::ProposeEditNote => (
                "Propose replacing an exact passage of a note. The user reviews a diff before anything changes. old_text must match the current note exactly and be unique; keep it short but unambiguous.",
                object(
                    json!({
                        "path": { "type": "string", "description": "Vault-relative note path." },
                        "old_text": { "type": "string", "description": "Exact current text to replace." },
                        "new_text": { "type": "string", "description": "Replacement Markdown." },
                        "rationale": { "type": "string", "description": "One sentence explaining the change." }
                    }),
                    &["path", "old_text", "new_text", "rationale"],
                ),
            ),
            Self::ProposeCreateNote => (
                "Propose creating a new Markdown note. The user reviews it before it is created. Use [[wikilinks]] only to notes that exist.",
                object(
                    json!({
                        "path": { "type": "string", "description": "New vault-relative path ending in .md." },
                        "content": { "type": "string", "description": "Full Markdown content." },
                        "rationale": { "type": "string", "description": "One sentence explaining why." }
                    }),
                    &["path", "content", "rationale"],
                ),
            ),
            Self::ProposeFlashcards => (
                "Propose atomic flashcards from a source note. The user picks which to keep. Check get_existing_cards first and do not repeat existing cards.",
                object(
                    json!({
                        "source_path": { "type": "string", "description": "Vault-relative path of the source note." },
                        "cards": { "type": "array", "items": flashcard_schema() }
                    }),
                    &["source_path", "cards"],
                ),
            ),
            Self::ProposeQuizQuestion => (
                "Ask the student one practice or exam question grounded in their notes. The app shows it as an interactive card with progressive hints; wait for the student's answer.",
                object(
                    json!({
                        "question": { "type": "string" },
                        "source_paths": { "type": "array", "items": { "type": "string" }, "description": "Notes the question is based on." },
                        "hints": { "type": "array", "items": { "type": "string" }, "description": "Progressive hints, from subtle to explicit, that never state the full answer." },
                        "rubric_points": { "type": "array", "items": { "type": "string" }, "description": "Points a complete answer must cover." }
                    }),
                    &["question", "source_paths", "hints", "rubric_points"],
                ),
            ),
            Self::GradeStudentAnswer => (
                "Grade the student's answer against the rubric and their notes. Cite sources as [[wikilinks]]. Suggest flashcards only for the gaps.",
                object(
                    json!({
                        "score_level": { "type": "string", "enum": ["excellent", "good", "partial", "insufficient"] },
                        "strengths": { "type": "array", "items": { "type": "string" } },
                        "gaps": { "type": "array", "items": { "type": "string" } },
                        "citations": { "type": "array", "items": { "type": "string" }, "description": "Source notes as [[wikilinks]]." },
                        "suggested_cards": { "type": "array", "items": flashcard_schema() }
                    }),
                    &[
                        "score_level",
                        "strengths",
                        "gaps",
                        "citations",
                        "suggested_cards",
                    ],
                ),
            ),
        };
        ToolDefinition {
            name: self.as_str().into(),
            description: description.into(),
            parameters,
        }
    }
}

/// Every tool the agent may call. Without vault reads only proposal tools are offered.
pub fn all_tool_definitions(allow_vault_reads: bool) -> Vec<ToolDefinition> {
    AgentToolName::ALL
        .into_iter()
        .filter(|tool| allow_vault_reads || tool.is_proposal())
        .map(AgentToolName::definition)
        .collect()
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": properties,
        "required": required,
    })
}

/// The flashcard item schema shared by the structured flashcard request and the tools.
pub fn flashcard_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["kind", "question", "answer", "markdown"],
        "properties": {
            "kind": { "type": "string", "enum": ["single_line", "multiline", "cloze"] },
            "question": { "type": "string" },
            "answer": { "type": "string" },
            "markdown": { "type": "string" }
        }
    })
}

pub const DEFAULT_SEARCH_LIMIT: u32 = 10;
pub const MAX_SEARCH_LIMIT: u32 = 50;
pub const DEFAULT_READ_LINES: u32 = 200;
pub const MAX_READ_LINES: u32 = 400;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SearchVaultArgs {
    pub query: String,
    #[serde(default)]
    pub limit: Option<u32>,
}

impl SearchVaultArgs {
    pub fn limit(&self) -> usize {
        self.limit
            .unwrap_or(DEFAULT_SEARCH_LIMIT)
            .clamp(1, MAX_SEARCH_LIMIT) as usize
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ReadNoteArgs {
    pub path: String,
    #[serde(default)]
    pub start_line: Option<u32>,
    #[serde(default)]
    pub max_lines: Option<u32>,
}

impl ReadNoteArgs {
    /// 1-based first line.
    pub fn start_line(&self) -> usize {
        self.start_line.unwrap_or(1).max(1) as usize
    }

    pub fn max_lines(&self) -> usize {
        self.max_lines
            .unwrap_or(DEFAULT_READ_LINES)
            .clamp(1, MAX_READ_LINES) as usize
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ListFolderArgs {
    /// Empty or missing means the vault root.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub recursive: Option<bool>,
}

impl ListFolderArgs {
    pub fn folder(&self) -> &str {
        self.path.as_deref().unwrap_or_default().trim_matches('/')
    }

    pub fn recursive(&self) -> bool {
        self.recursive.unwrap_or(false)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PathArgs {
    pub path: String,
}

pub type GetLinksArgs = PathArgs;
pub type GetExistingCardsArgs = PathArgs;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ListTagsArgs {
    #[serde(default)]
    pub prefix: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct StudyOverviewArgs {
    #[serde(default, alias = "exam_id_or_scope", alias = "exam_id")]
    pub scope: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditNoteProposal {
    pub path: String,
    pub old_text: String,
    pub new_text: String,
    #[serde(default)]
    pub rationale: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateNoteProposal {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub rationale: String,
}

/// Flashcards that passed the study parser; `skipped` counts invalid ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlashcardsProposal {
    pub source_path: String,
    pub cards: Vec<SuggestedFlashcard>,
    pub skipped: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuizQuestionProposal {
    pub question: String,
    #[serde(default)]
    pub source_paths: Vec<String>,
    #[serde(default)]
    pub hints: Vec<String>,
    #[serde(default)]
    pub rubric_points: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradeLevel {
    Excellent,
    Good,
    Partial,
    Insufficient,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudentGradeProposal {
    pub score_level: GradeLevel,
    pub strengths: Vec<String>,
    pub gaps: Vec<String>,
    /// Source notes as `[[wikilinks]]`.
    pub citations: Vec<String>,
    /// Valid cards for the gaps; invalid ones are dropped and counted in `skipped_cards`.
    pub suggested_cards: Vec<SuggestedFlashcard>,
    pub skipped_cards: usize,
}

/// A tool call with parsed arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentToolCall {
    SearchVault(SearchVaultArgs),
    ReadNote(ReadNoteArgs),
    ListFolder(ListFolderArgs),
    GetLinks(GetLinksArgs),
    ListTags(ListTagsArgs),
    GetStudyOverview(StudyOverviewArgs),
    GetExistingCards(GetExistingCardsArgs),
    ProposeEditNote(EditNoteProposal),
    ProposeCreateNote(CreateNoteProposal),
    ProposeFlashcards(FlashcardsProposal),
    ProposeQuizQuestion(QuizQuestionProposal),
    GradeStudentAnswer(StudentGradeProposal),
}

impl AgentToolCall {
    /// Parses a model tool call. Errors never include the model's text.
    pub fn parse(call: &ToolCall) -> Result<Self, AiError> {
        let tool = AgentToolName::parse(&call.name)
            .ok_or_else(|| AiError::Parse("unknown tool".into()))?;
        let arguments = if call.arguments.trim().is_empty() {
            "{}"
        } else {
            &call.arguments
        };
        Ok(match tool {
            AgentToolName::SearchVault => Self::SearchVault(parse_args(arguments)?),
            AgentToolName::ReadNote => Self::ReadNote(parse_args(arguments)?),
            AgentToolName::ListFolder => Self::ListFolder(parse_args(arguments)?),
            AgentToolName::GetLinks => Self::GetLinks(parse_args(arguments)?),
            AgentToolName::ListTags => Self::ListTags(parse_args(arguments)?),
            AgentToolName::GetStudyOverview => Self::GetStudyOverview(parse_args(arguments)?),
            AgentToolName::GetExistingCards => Self::GetExistingCards(parse_args(arguments)?),
            AgentToolName::ProposeEditNote => Self::ProposeEditNote(parse_args(arguments)?),
            AgentToolName::ProposeCreateNote => Self::ProposeCreateNote(parse_args(arguments)?),
            AgentToolName::ProposeFlashcards => {
                Self::ProposeFlashcards(parse_flashcards_proposal(arguments)?)
            }
            AgentToolName::ProposeQuizQuestion => Self::ProposeQuizQuestion(parse_args(arguments)?),
            AgentToolName::GradeStudentAnswer => {
                Self::GradeStudentAnswer(parse_student_grade(arguments)?)
            }
        })
    }

    pub fn name(&self) -> AgentToolName {
        match self {
            Self::SearchVault(_) => AgentToolName::SearchVault,
            Self::ReadNote(_) => AgentToolName::ReadNote,
            Self::ListFolder(_) => AgentToolName::ListFolder,
            Self::GetLinks(_) => AgentToolName::GetLinks,
            Self::ListTags(_) => AgentToolName::ListTags,
            Self::GetStudyOverview(_) => AgentToolName::GetStudyOverview,
            Self::GetExistingCards(_) => AgentToolName::GetExistingCards,
            Self::ProposeEditNote(_) => AgentToolName::ProposeEditNote,
            Self::ProposeCreateNote(_) => AgentToolName::ProposeCreateNote,
            Self::ProposeFlashcards(_) => AgentToolName::ProposeFlashcards,
            Self::ProposeQuizQuestion(_) => AgentToolName::ProposeQuizQuestion,
            Self::GradeStudentAnswer(_) => AgentToolName::GradeStudentAnswer,
        }
    }
}

/// Deserializes tool arguments, hiding the model's text from the error.
pub fn parse_args<T: DeserializeOwned>(arguments: &str) -> Result<T, AiError> {
    serde_json::from_str(arguments).map_err(|_| AiError::Parse("invalid tool arguments".into()))
}

pub fn parse_flashcards_proposal(arguments: &str) -> Result<FlashcardsProposal, AiError> {
    #[derive(Deserialize)]
    struct Raw {
        source_path: String,
        #[serde(default)]
        cards: Vec<Value>,
    }
    let raw: Raw = parse_args(arguments)?;
    let (cards, skipped) = parse_flashcard_values(raw.cards);
    Ok(FlashcardsProposal {
        source_path: raw.source_path,
        cards,
        skipped,
    })
}

pub fn parse_student_grade(arguments: &str) -> Result<StudentGradeProposal, AiError> {
    #[derive(Deserialize)]
    struct Raw {
        score_level: GradeLevel,
        #[serde(default)]
        strengths: Vec<String>,
        #[serde(default)]
        gaps: Vec<String>,
        #[serde(default)]
        citations: Vec<String>,
        #[serde(default)]
        suggested_cards: Vec<Value>,
    }
    let raw: Raw = parse_args(arguments)?;
    let (suggested_cards, skipped_cards) = parse_flashcard_values(raw.suggested_cards);
    Ok(StudentGradeProposal {
        score_level: raw.score_level,
        strengths: raw.strengths,
        gaps: raw.gaps,
        citations: raw.citations,
        suggested_cards,
        skipped_cards,
    })
}
