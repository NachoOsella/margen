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
    pub char_count: usize,
    pub truncated: bool,
    pub extra_notes: usize,
}

pub fn build_note_context(
    input: NoteContextInput,
    max_chars: usize,
) -> (NoteContextSummary, String) {
    let selection = input
        .selection
        .as_deref()
        .filter(|text| !text.trim().is_empty());
    let mut context = String::new();
    let mut remaining = max_chars;
    let mut truncated = false;
    for segment in [
        "Note: ",
        &input.title,
        " (",
        &input.path,
        ")\n\n",
        selection.unwrap_or(&input.content),
    ] {
        truncated |= !append(&mut context, &mut remaining, segment);
    }
    let mut extra_notes = 0;
    for (path, snippet) in input.backlink_snippets {
        if snippet.trim().is_empty() {
            continue;
        }
        // Don't use the rest of the budget on a backlink label without any snippet.
        let header = format!("\n\nBacklink: {path}\n");
        if remaining <= header.chars().count() {
            truncated = true;
            break;
        }
        append(&mut context, &mut remaining, &header);
        extra_notes += 1;
        if !append(&mut context, &mut remaining, &snippet) {
            truncated = true;
            break;
        }
    }
    (
        NoteContextSummary {
            path: input.path,
            used_selection: selection.is_some(),
            char_count: max_chars - remaining,
            truncated,
            extra_notes,
        },
        context,
    )
}

fn append(context: &mut String, remaining: &mut usize, segment: &str) -> bool {
    let Some((end, _)) = segment.char_indices().nth(*remaining) else {
        context.push_str(segment);
        *remaining -= segment.chars().count();
        return true;
    };
    context.push_str(&segment[..end]);
    *remaining = 0;
    false
}
