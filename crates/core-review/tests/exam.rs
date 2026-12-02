use core_review::{Exam, Subject};
use time::macros::date;

fn exam() -> Exam {
    Exam {
        id: "e1".to_string(),
        name: "Midterm".to_string(),
        date: date!(2025 - 03 - 14),
        subject: Subject::parse("Biology/"),
        priority_notes: Vec::new(),
    }
}

#[test]
fn an_exam_line_without_priority_notes_parses_and_writes_identically() {
    let line =
        "{\"id\":\"e1\",\"name\":\"Midterm\",\"date\":\"2025-03-14\",\"folders\":[\"Biology\"]}";
    let exams = Exam::parse_all(line);

    assert_eq!(exams, [exam()]);
    assert!(exams[0].priority_notes.is_empty());
    assert_eq!(exams[0].to_jsonl(), line);
    assert!(!exams[0].to_jsonl().contains("priority_notes"));
}

#[test]
fn priority_notes_round_trip_and_are_trimmed_and_deduplicated() {
    let line = concat!(
        "{\"id\":\"e1\",\"name\":\"Midterm\",\"date\":\"2025-03-14\",",
        "\"priority_notes\":[\" ./Notes/Cells.md \",\"Notes/Cells.md\",\"\",\"/Notes/Atoms.md/\"],",
        "\"folders\":[\"Biology\"]}"
    );
    let exams = Exam::parse_all(line);

    assert_eq!(
        exams[0].priority_notes,
        ["Notes/Cells.md", "Notes/Atoms.md"]
    );
    assert_eq!(
        exams[0].to_jsonl(),
        concat!(
            "{\"id\":\"e1\",\"name\":\"Midterm\",\"date\":\"2025-03-14\",",
            "\"priority_notes\":[\"Notes/Cells.md\",\"Notes/Atoms.md\"],",
            "\"folders\":[\"Biology\"]}"
        )
    );
}

#[test]
fn with_priority_notes_normalizes_the_paths() {
    let exam = exam().with_priority_notes([
        " ./Notes/Cells.md ",
        "/Notes/Atoms.md/",
        "",
        "Notes/Cells.md",
        "Notes/Molecules.md",
    ]);

    assert_eq!(
        exam.priority_notes,
        ["Notes/Cells.md", "Notes/Atoms.md", "Notes/Molecules.md"]
    );
    assert!(exam.prioritizes("Notes/Cells.md"));
    assert!(exam.prioritizes("./Notes/Atoms.md"));
    assert!(!exam.prioritizes("Notes/Cell.md"));
    assert!(!exam.prioritizes(""));
    assert!(!exam.prioritizes("Biology/Cells.md"));
}

#[test]
fn a_later_line_replaces_the_priority_notes_and_a_removal_hides_the_exam() {
    let mut exam = exam();
    let before = exam.to_jsonl();
    exam.priority_notes = vec!["Notes/Cells.md".to_string()];
    let after = exam.to_jsonl();

    let text = format!("{before}\n{after}\n");
    assert_eq!(Exam::parse_all(&text), [exam.clone()]);
    assert_eq!(Exam::parse_all(&text)[0].priority_notes, ["Notes/Cells.md"]);

    let removed = format!("{text}{}\n", Exam::removal("e1"));
    assert!(Exam::parse_all(&removed).is_empty());
}

#[test]
fn a_malformed_priority_notes_field_keeps_the_other_lines() {
    let text = concat!(
        "{\"id\":\"a\",\"name\":\"A\",\"date\":\"2025-01-02\",\"priority_notes\":\"Notes/A.md\"}\n",
        "{\"id\":\"b\",\"name\":\"B\",\"date\":\"2025-01-03\",\"priority_notes\":[\"Notes/B.md\"]}\n",
    );

    let exams = Exam::parse_all(text);
    assert_eq!(exams.len(), 1);
    assert_eq!(exams[0].id, "b");
    assert_eq!(exams[0].priority_notes, ["Notes/B.md"]);
}
