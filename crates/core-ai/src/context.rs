pub const DEFAULT_CONTEXT_BUDGET: usize = 24_000;

#[derive(Clone)]
pub struct NoteContextInput {
    pub path: String,
    pub title: String,
    pub content: String,
    pub selection: Option<String>,
    pub backlink_snippets: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteContextSummary {
    pub path: String,
    pub used_selection: bool,
    /// Exact number of characters in the built context, header included.
    pub char_count: usize,
    pub truncated: bool,
    pub extra_notes: usize,
    /// Characters the full context would have had without a budget.
    pub source_chars: usize,
}

/// The header that starts every note context: `Note: {title} ({path})\n\n`.
pub fn note_context_header(title: &str, path: &str) -> String {
    format!("Note: {title} ({path})\n\n")
}

/// The header placed before each backlink snippet.
pub fn backlink_header(path: &str) -> String {
    format!("\n\nBacklink: {path}\n")
}

/// The summary [`build_note_context`] would return, without keeping the text.
pub fn note_context_summary(input: &NoteContextInput, max_chars: usize) -> NoteContextSummary {
    build_note_context(input.clone(), max_chars).0
}

/// Builds the note context within `max_chars` characters. When the note or a backlink does
/// not fit, it is cut at the last paragraph break, else the last line break, as long as that
/// keeps at least half of the space left; otherwise at a character boundary.
pub fn build_note_context(
    input: NoteContextInput,
    max_chars: usize,
) -> (NoteContextSummary, String) {
    let selection = input
        .selection
        .as_deref()
        .filter(|text| !text.trim().is_empty());
    let body = selection.unwrap_or(&input.content);
    let header = note_context_header(&input.title, &input.path);
    let mut source_chars = header.chars().count() + body.chars().count();
    let mut context = String::new();
    let mut remaining = max_chars;
    let mut truncated = !append(&mut context, &mut remaining, &header, false);
    truncated |= !append(&mut context, &mut remaining, body, true);
    let mut extra_notes = 0;
    for (path, snippet) in &input.backlink_snippets {
        if snippet.trim().is_empty() {
            continue;
        }
        let header = backlink_header(path);
        source_chars += header.chars().count() + snippet.chars().count();
        if truncated {
            continue;
        }
        // Don't use the rest of the budget on a backlink label without any snippet.
        if remaining <= header.chars().count() {
            truncated = true;
            continue;
        }
        append(&mut context, &mut remaining, &header, false);
        extra_notes += 1;
        if !append(&mut context, &mut remaining, snippet, true) {
            truncated = true;
        }
    }
    (
        NoteContextSummary {
            path: input.path,
            used_selection: selection.is_some(),
            char_count: context.chars().count(),
            truncated,
            extra_notes,
            source_chars,
        },
        context,
    )
}

fn append(context: &mut String, remaining: &mut usize, segment: &str, at_boundary: bool) -> bool {
    let Some((end, _)) = segment.char_indices().nth(*remaining) else {
        context.push_str(segment);
        *remaining -= segment.chars().count();
        return true;
    };
    let mut cut = end;
    if at_boundary {
        let head = &segment[..end];
        let keep = |index: usize| head[..index].chars().count() * 2 >= *remaining;
        if let Some(index) = head.rfind("\n\n").filter(|&index| keep(index)) {
            cut = index;
        } else if let Some(index) = head.rfind('\n').filter(|&index| keep(index)) {
            cut = index;
        }
    }
    context.push_str(&segment[..cut]);
    *remaining = 0;
    false
}
