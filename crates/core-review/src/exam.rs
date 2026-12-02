//! Exams and the subjects a session or an exam covers, as stored in `.app/study/exams.jsonl`.

use serde::{Deserialize, Serialize};
use time::{Date, Month};

/// Exam file path, relative to the vault root. The file syncs with the notes.
pub const EXAMS_PATH: &str = ".app/study/exams.jsonl";

/// A set of notes named by folders, tags and note paths. A note belongs to the subject when any
/// of them matches it.
///
/// ```
/// use core_review::Subject;
///
/// let subject = Subject::parse("Biology/, #exam/midterm, Notes/Cells.md");
/// assert!(subject.contains("Biology/Plants.md", &[]));
/// assert!(subject.contains("Other.md", &["Exam/Midterm/Week1".to_string()]));
/// assert!(subject.contains("Notes/Cells.md", &[]));
/// assert!(!subject.contains("Biologyx.md", &[]));
/// assert_eq!(subject.to_string(), "Biology/, #exam/midterm, Notes/Cells.md");
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    /// Vault-relative folders, without a trailing `/`. A folder holds its subfolders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// Tags without `#`. A tag holds its nested tags, and case does not matter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Vault-relative note paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl Subject {
    /// Reads a comma-separated list: `#tag` is a tag, a path ending in `.md` is a note, anything
    /// else is a folder. Empty items and repeats are dropped.
    pub fn parse(text: &str) -> Self {
        let mut subject = Self::default();
        for item in text.split(',') {
            let item = item.trim();
            if let Some(tag) = item.strip_prefix('#') {
                let tag = tag.trim_matches('/');
                if !tag.is_empty() && !subject.tags.iter().any(|known| known == tag) {
                    subject.tags.push(tag.to_owned());
                }
                continue;
            }
            let path = item.trim_start_matches("./").trim_matches('/');
            if path.is_empty() {
                continue;
            }
            let list = if path.to_ascii_lowercase().ends_with(".md") {
                &mut subject.notes
            } else {
                &mut subject.folders
            };
            if !list.iter().any(|known| known == path) {
                list.push(path.to_owned());
            }
        }
        subject
    }

    /// Whether the subject names nothing. An empty subject holds no note.
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.tags.is_empty() && self.notes.is_empty()
    }

    /// Whether the note at `path`, carrying `tags` (without `#`), belongs to the subject.
    pub fn contains(&self, path: &str, tags: &[String]) -> bool {
        self.notes.iter().any(|note| note == path)
            || self.folders.iter().any(|folder| {
                path.strip_prefix(folder.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            })
            || self.tags.iter().any(|wanted| {
                tags.iter().any(|tag| {
                    let tag = tag.trim_start_matches('#');
                    tag.len() >= wanted.len()
                        && tag.is_char_boundary(wanted.len())
                        && tag[..wanted.len()].eq_ignore_ascii_case(wanted)
                        && tag[wanted.len()..].chars().next().is_none_or(|c| c == '/')
                })
            })
    }
}

/// The subject as [`Subject::parse`] reads it.
impl std::fmt::Display for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let items = self
            .folders
            .iter()
            .map(|folder| format!("{folder}/"))
            .chain(self.tags.iter().map(|tag| format!("#{tag}")))
            .chain(self.notes.iter().cloned());
        f.write_str(&items.collect::<Vec<_>>().join(", "))
    }
}

/// An exam: a name, a date and the subject it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exam {
    /// A random id the app generates once, so an exam added on two devices stays two exams.
    pub id: String,
    pub name: String,
    pub date: Date,
    pub subject: Subject,
    /// Vault-relative notes whose cards a session shows first. An exam without priority notes
    /// keeps the ordinary due order. Build it with [`Exam::with_priority_notes`] so paths are
    /// trimmed and deduplicated.
    pub priority_notes: Vec<String>,
}

/// One line of the exam file: an exam, or the removal of one.
#[derive(Serialize, Deserialize)]
struct Line {
    id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    date: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    priority_notes: Vec<String>,
    #[serde(default, flatten)]
    subject: Subject,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    deleted: bool,
}

/// A note path as the exam file holds it: trimmed, without a leading `./` or surrounding `/`.
fn normalize_note(note: &str) -> Option<String> {
    let note = note.trim().trim_start_matches("./").trim_matches('/');
    (!note.is_empty()).then(|| note.to_owned())
}

/// Note paths trimmed and deduplicated, keeping the caller's order.
fn normalize_notes(notes: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    for note in notes {
        let Some(note) = normalize_note(&note) else {
            continue;
        };
        if !normalized.contains(&note) {
            normalized.push(note);
        }
    }
    normalized
}

impl Exam {
    /// The same exam prioritizing `notes`, trimmed, without a leading `./` or surrounding `/`,
    /// and deduplicated. Empty paths are dropped.
    pub fn with_priority_notes<S: Into<String>>(
        mut self,
        notes: impl IntoIterator<Item = S>,
    ) -> Self {
        self.priority_notes = normalize_notes(notes.into_iter().map(Into::into));
        self
    }

    /// Whether `note`, a vault-relative path, is one of this exam's priority notes.
    pub fn prioritizes(&self, note: &str) -> bool {
        let note = note.trim().trim_start_matches("./").trim_matches('/');
        !note.is_empty() && self.priority_notes.iter().any(|known| known == note)
    }

    /// The line that records this exam. A later line with the same id replaces it.
    pub fn to_jsonl(&self) -> String {
        let line = Line {
            id: self.id.clone(),
            name: self.name.clone(),
            date: format_date(self.date),
            priority_notes: self.priority_notes.clone(),
            subject: self.subject.clone(),
            deleted: false,
        };
        serde_json::to_string(&line).expect("an exam always serializes")
    }

    /// The line that removes the exam `id`. Earlier lines stay, so the file is only appended to.
    pub fn removal(id: &str) -> String {
        let line = Line {
            id: id.to_owned(),
            name: String::new(),
            date: String::new(),
            priority_notes: Vec::new(),
            subject: Subject::default(),
            deleted: true,
        };
        serde_json::to_string(&line).expect("a removal always serializes")
    }

    /// The exams the file holds, by date and then name. A later line for an id replaces the
    /// earlier one, a removal hides the exam, and a line that does not parse is ignored.
    ///
    /// ```
    /// use core_review::{Exam, Subject};
    /// use time::macros::date;
    ///
    /// let exam = Exam {
    ///     id: "e1".to_string(),
    ///     name: "Midterm".to_string(),
    ///     date: date!(2025-03-14),
    ///     subject: Subject::parse("Biology/"),
    ///     priority_notes: Vec::new(),
    /// };
    /// let file = format!("{}\nnot json\n", exam.to_jsonl());
    /// assert_eq!(Exam::parse_all(&file), [exam.clone()]);
    ///
    /// let removed = format!("{file}{}\n", Exam::removal("e1"));
    /// assert!(Exam::parse_all(&removed).is_empty());
    /// ```
    pub fn parse_all(text: &str) -> Vec<Self> {
        let mut exams: Vec<Self> = Vec::new();
        for line in text.lines() {
            let Ok(line) = serde_json::from_str::<Line>(line) else {
                continue;
            };
            exams.retain(|exam| exam.id != line.id);
            if line.deleted {
                continue;
            }
            let Some(date) = parse_date(&line.date) else {
                continue;
            };
            exams.push(Self {
                id: line.id,
                name: line.name,
                date,
                subject: line.subject,
                priority_notes: normalize_notes(line.priority_notes),
            });
        }
        exams.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.name.cmp(&b.name)));
        exams
    }
}

/// A date written `YYYY-MM-DD`.
///
/// ```
/// use core_review::parse_date;
/// use time::macros::date;
///
/// assert_eq!(parse_date("2025-03-14"), Some(date!(2025-03-14)));
/// assert_eq!(parse_date(" 2025-3-4 "), Some(date!(2025-03-04)));
/// assert_eq!(parse_date("2025-02-30"), None);
/// assert_eq!(parse_date("14/03/2025"), None);
/// ```
pub fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.trim().split('-');
    let year = parts.next()?.parse::<i32>().ok()?;
    let month = parts.next()?.parse::<u8>().ok()?;
    let day = parts.next()?.parse::<u8>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Date::from_calendar_date(year, Month::try_from(month).ok()?, day).ok()
}

/// `date` as `YYYY-MM-DD`.
pub fn format_date(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|tag| (*tag).to_owned()).collect()
    }

    #[test]
    fn parses_folders_tags_and_notes() {
        let subject = Subject::parse(" ./Bio/ , #Exam/, Notes/A.md, , Bio, #exam/");
        assert_eq!(subject.folders, ["Bio"]);
        assert_eq!(subject.tags, ["Exam", "exam"]);
        assert_eq!(subject.notes, ["Notes/A.md"]);
        assert!(Subject::parse(" , #, /").is_empty());
    }

    #[test]
    fn folders_hold_subfolders_but_not_siblings_with_the_same_prefix() {
        let subject = Subject::parse("Bio");
        assert!(subject.contains("Bio/A.md", &[]));
        assert!(subject.contains("Bio/Cells/B.md", &[]));
        assert!(!subject.contains("Biology/A.md", &[]));
        assert!(!subject.contains("Bio.md", &[]));
    }

    #[test]
    fn tags_match_nested_tags_and_ignore_case() {
        let subject = Subject::parse("#bio");
        assert!(subject.contains("A.md", &tags(&["Bio"])));
        assert!(subject.contains("A.md", &tags(&["#bio/cells"])));
        assert!(!subject.contains("A.md", &tags(&["biology"])));
        assert!(!subject.contains("A.md", &tags(&["chem/bio"])));
        assert!(!Subject::default().contains("A.md", &tags(&["bio"])));
    }

    #[test]
    fn a_later_line_replaces_an_exam_and_order_follows_the_date() {
        let mut first = Exam {
            id: "a".into(),
            name: "Final".into(),
            date: date!(2025 - 06 - 01),
            subject: Subject::parse("#bio"),
            priority_notes: Vec::new(),
        };
        let second = Exam {
            id: "b".into(),
            name: "Midterm".into(),
            date: date!(2025 - 04 - 01),
            subject: Subject::parse("Chem/"),
            priority_notes: Vec::new(),
        };
        let mut text = format!("{}\n{}\n", first.to_jsonl(), second.to_jsonl());
        first.name = "Final exam".into();
        text.push_str(&first.to_jsonl());
        assert_eq!(Exam::parse_all(&text), [second.clone(), first]);
        text.push('\n');
        text.push_str(&Exam::removal("a"));
        assert_eq!(Exam::parse_all(&text), [second]);
    }

    #[test]
    fn unknown_fields_and_bad_dates_are_tolerated() {
        let text = concat!(
            "{\"id\":\"x\",\"name\":\"N\",\"date\":\"2025-01-02\",\"tags\":[\"t\"],\"color\":1}\n",
            "{\"id\":\"y\",\"name\":\"N\",\"date\":\"soon\"}\n",
        );
        let exams = Exam::parse_all(text);
        assert_eq!(exams.len(), 1);
        assert_eq!(exams[0].subject.tags, ["t"]);
        assert!(exams[0].priority_notes.is_empty());
        assert_eq!(format_date(exams[0].date), "2025-01-02");
    }
}
