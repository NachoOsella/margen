use std::collections::BTreeSet;
use std::ops::Range;
use std::time::{Duration, Instant};

use core_editor::{Buffer, Decorator, StyledSpan, Syntax};

fn decorate(source: &str) -> Vec<core_editor::LineDecoration> {
    decorate_active(source, &[])
}

fn decorate_active(source: &str, active: &[usize]) -> Vec<core_editor::LineDecoration> {
    let buffer = Buffer::new(source);
    let active = active.iter().copied().collect::<BTreeSet<_>>();
    Decorator::new().decorate(&buffer, &active).to_vec()
}

fn span(range: Range<usize>, syntax: Syntax) -> StyledSpan {
    StyledSpan { range, syntax }
}

/// Conceal ranges from `(start, end)` pairs; a plain array of one range trips a clippy lint.
fn ranges(pairs: &[(usize, usize)]) -> Vec<Range<usize>> {
    pairs.iter().map(|&(start, end)| start..end).collect()
}

#[test]
fn heading_spans_its_text_and_conceals_the_hashes() {
    let lines = decorate("# Título\n\ntext\n");
    assert_eq!(lines[0].spans, [span(2..9, Syntax::Heading(1))]);
    assert_eq!(lines[0].conceal, ranges(&[(0, 2)]));
    assert!(lines[1].spans.is_empty());
    assert!(lines[2].spans.is_empty());
    assert!(lines[2].conceal.is_empty());
}

#[test]
fn active_lines_keep_their_markers() {
    let lines = decorate_active("# Título\n**fuerte**\n", &[0, 1]);
    assert_eq!(lines[0].spans, [span(2..9, Syntax::Heading(1))]);
    assert!(lines[0].conceal.is_empty());
    assert_eq!(lines[1].spans, [span(2..8, Syntax::Bold)]);
    assert!(lines[1].conceal.is_empty());
}

#[test]
fn inline_styles_report_spans_and_marker_ranges() {
    let source = "a **b** *c* ~~d~~ `e` ==f==";
    let line = &decorate(source)[0];
    assert_eq!(
        line.spans,
        [
            span(4..5, Syntax::Bold),
            span(9..10, Syntax::Italic),
            span(14..15, Syntax::Strike),
            span(19..20, Syntax::InlineCode),
            span(24..25, Syntax::Highlight),
        ]
    );
    assert_eq!(
        line.conceal,
        [
            2..4,
            5..7,
            8..9,
            10..11,
            12..14,
            15..17,
            18..19,
            20..21,
            22..24,
            25..27,
        ]
    );
}

#[test]
fn nested_inline_styles_are_decorated() {
    let line = &decorate("**bold *italic* bold**")[0];
    assert_eq!(
        line.spans,
        [span(2..20, Syntax::Bold), span(8..14, Syntax::Italic)]
    );
    assert_eq!(line.conceal, [0..2, 7..8, 14..15, 20..22]);
}

#[test]
fn code_spans_do_not_scan_their_content() {
    let line = &decorate("`**no**` and **yes**")[0];
    assert_eq!(
        line.spans,
        [span(1..7, Syntax::InlineCode), span(15..18, Syntax::Bold)]
    );
    assert_eq!(line.conceal, [0..1, 7..8, 13..15, 18..20]);
}

#[test]
fn links_conceal_the_target_and_keep_the_text() {
    let line = &decorate("See [docs](https://x.y) now")[0];
    assert_eq!(line.spans, [span(5..9, Syntax::Link)]);
    assert_eq!(line.conceal, ranges(&[(4, 5), (9, 23)]));
}

#[test]
fn wikilinks_conceal_brackets_and_the_target_when_aliased() {
    let line = &decorate("See [[Note]] here")[0];
    assert_eq!(line.spans, [span(6..10, Syntax::WikiLink)]);
    assert_eq!(line.conceal, [4..6, 10..12]);

    let line = &decorate("[[Note|alias]]")[0];
    assert_eq!(line.spans, [span(7..12, Syntax::WikiLink)]);
    assert_eq!(line.conceal, [0..7, 12..14]);

    let line = &decorate("![[img.png]]")[0];
    assert_eq!(line.spans, [span(3..10, Syntax::WikiLink)]);
    assert_eq!(line.conceal, [0..3, 10..12]);
}

#[test]
fn tags_keep_their_hash_and_avoid_urls() {
    let line = &decorate("a #tag and #tag/sub.")[0];
    assert_eq!(
        line.spans,
        [span(2..6, Syntax::Tag), span(11..19, Syntax::Tag)]
    );
    assert!(line.conceal.is_empty());

    let line = &decorate("https://x.y/#frag #123")[0];
    assert!(line.spans.is_empty());
}

#[test]
fn list_quote_and_task_markers_are_spans_not_concealed() {
    let line = &decorate("- [x] done")[0];
    assert_eq!(
        line.spans,
        [
            span(0..1, Syntax::ListMarker),
            span(2..5, Syntax::Task { checked: true }),
        ]
    );
    assert!(line.conceal.is_empty());

    let line = &decorate("> quote")[0];
    assert_eq!(line.spans, [span(0..2, Syntax::Quote)]);

    let line = &decorate("> - [ ] item")[0];
    assert_eq!(
        line.spans,
        [
            span(0..2, Syntax::Quote),
            span(2..3, Syntax::ListMarker),
            span(4..7, Syntax::Task { checked: false }),
        ]
    );
}

#[test]
fn fenced_code_hides_the_fence_and_skips_inline_scanning() {
    let lines = decorate("```rust\n**not bold**\n```\n");
    assert!(lines[0].is_fence);
    assert!(lines[0].in_code);
    assert_eq!(lines[0].conceal, ranges(&[(0, 7)]));
    assert!(lines[1].in_code);
    assert!(lines[1].spans.is_empty());
    assert!(lines[1].conceal.is_empty());
    assert!(lines[2].is_fence);
    assert_eq!(lines[2].conceal, ranges(&[(0, 3)]));
    assert!(!lines[3].in_code);
}

#[test]
fn active_fence_lines_stay_visible() {
    let lines = decorate_active("~~~\ncode\n~~~\n", &[0, 2]);
    assert!(lines[0].conceal.is_empty());
    assert!(lines[1].in_code);
    assert!(lines[2].conceal.is_empty());
}

#[test]
fn multibyte_text_keeps_character_ranges() {
    let line = &decorate("Résumé **ñandú**")[0];
    assert_eq!(line.spans, [span(11..18, Syntax::Bold)]);
    assert_eq!(line.conceal, [9..11, 18..20]);
}

#[test]
fn decorator_reuses_unchanged_lines_and_follows_edits() {
    let mut decorator = Decorator::new();
    let active = BTreeSet::new();

    let buffer = Buffer::new("# One\n\ntext\n");
    let first = decorator.decorate(&buffer, &active).to_vec();
    assert_eq!(first[0].spans, [span(2..5, Syntax::Heading(1))]);

    let shifted = Buffer::new("# One\n\nnew line\n\ntext\n");
    let second = decorator.decorate(&shifted, &active);
    assert_eq!(second[2].line, 2);
    assert!(second[2].spans.is_empty());
    assert_eq!(second[4].line, 4);
    assert_eq!(second[0].conceal, ranges(&[(0, 2)]));

    let changed = Buffer::new("## One\n\ntext\n");
    let third = decorator.decorate(&changed, &active);
    assert_eq!(third[0].spans, [span(3..6, Syntax::Heading(2))]);
    assert_eq!(third[0].conceal, ranges(&[(0, 3)]));

    let active = BTreeSet::from([0]);
    let fourth = decorator.decorate(&changed, &active);
    assert!(fourth[0].conceal.is_empty());

    let shorter = Buffer::new("# Uno\n");
    let fifth = decorator.decorate(&shorter, &BTreeSet::new());
    assert_eq!(fifth.len(), 2);
    assert_eq!(fifth[0].conceal, ranges(&[(0, 2)]));
}

#[test]
fn a_heading_inside_a_quote_is_decorated() {
    let line = &decorate("> ## Quote")[0];
    assert_eq!(
        line.spans,
        [span(0..2, Syntax::Quote), span(5..10, Syntax::Heading(2))]
    );
    assert_eq!(line.conceal, ranges(&[(2, 5)]));
}

fn synthetic_note(lines: usize) -> String {
    let mut source = String::with_capacity(lines * 40);
    for index in 0..lines {
        match index % 12 {
            0 => source.push_str(&format!("## Section {index}\n")),
            1 => {
                source.push_str("A paragraph with **bold**, *italic*, `code`, [[Wiki]] and #tag.\n")
            }
            2 => source.push_str("- a list item\n- [ ] a task\n"),
            3 => source.push_str("> a quote with [a link](https://example.com)\n"),
            4 => source.push_str("```rust\nfn main() {}\n```\n"),
            _ => source.push_str(&format!("Plain line {index} with more text to scan.\n")),
        }
    }
    source
}

#[test]
#[ignore = "benchmark: decoration, caret moves and edits on a 10k-line note"]
fn decorate_ten_thousand_lines() {
    let source = synthetic_note(10_000);
    let mut editor = core_editor::Editor::new(&source);
    let mut decorator = Decorator::new();
    let active = BTreeSet::new();

    let start = Instant::now();
    let lines = decorator.decorate(editor.buffer(), &active);
    let cold = start.elapsed();
    assert_eq!(lines.len(), editor.buffer().line_count());

    let start = Instant::now();
    decorator.decorate(editor.buffer(), &active);
    let revalidate = start.elapsed();

    let with_caret = BTreeSet::from([5]);
    let start = Instant::now();
    decorator.decorate_active(editor.buffer(), &with_caret);
    let caret_move = start.elapsed();

    // Typing at the end invalidates only the tail.
    editor.set_caret(editor.buffer().len_bytes());
    let mut tail_total = Duration::ZERO;
    for index in 0..20 {
        assert!(editor.apply(core_editor::Command::InsertText("x".into()), index,));
        let edit = editor.take_edit().unwrap();
        let start = Instant::now();
        decorator.decorate_after_edit(editor.buffer(), &active, edit);
        tail_total += start.elapsed();
    }
    let tail_edit = tail_total / 20;

    // Typing at the start rescans the exposed tail but hashes none of it.
    editor.set_caret(0);
    let mut head_total = Duration::ZERO;
    for index in 0..20 {
        assert!(editor.apply(core_editor::Command::InsertText("y".into()), 100 + index,));
        let edit = editor.take_edit().unwrap();
        let start = Instant::now();
        decorator.decorate_after_edit(editor.buffer(), &active, edit);
        head_total += start.elapsed();
    }
    let head_edit = head_total / 20;

    // A 10k-byte line of '[' must scan forward once, never rescan suffixes.
    let brackets = Buffer::new(&format!("{}\n", "[".repeat(10_000)));
    let mut bracket_decorator = Decorator::new();
    let start = Instant::now();
    bracket_decorator.decorate(&brackets, &BTreeSet::new());
    let bracket_line = start.elapsed();

    eprintln!(
        "10k-line decoration: cold {cold:?}, revalidate {revalidate:?}, caret move {caret_move:?}, \
         tail edit {tail_edit:?}, head edit {head_edit:?}; 10k '[' line {bracket_line:?}"
    );
    assert!(
        cold < Duration::from_secs(3),
        "cold decoration took {cold:?}"
    );
    assert!(
        tail_edit < Duration::from_secs(1),
        "tail edit took {tail_edit:?}"
    );
    assert!(
        head_edit < Duration::from_secs(1),
        "head edit took {head_edit:?}"
    );
    let bracket_limit = if cfg!(debug_assertions) {
        Duration::from_millis(200)
    } else {
        Duration::from_millis(2)
    };
    assert!(
        bracket_line < bracket_limit,
        "10k '[' line took {bracket_line:?}"
    );
}

#[test]
fn emphasis_does_not_close_inside_a_code_span() {
    let line = &decorate("**a `b**` c**")[0];
    assert_eq!(
        line.spans,
        [span(2..11, Syntax::Bold), span(5..8, Syntax::InlineCode)]
    );
    assert_eq!(line.conceal, [0..2, 4..5, 8..9, 11..13]);
}

#[test]
fn nested_emphasis_shares_the_closing_run() {
    let line = &decorate("**bold and *nested***")[0];
    assert_eq!(
        line.spans,
        [span(2..18, Syntax::Bold), span(12..18, Syntax::Italic)]
    );
    assert_eq!(line.conceal, [0..2, 11..12, 18..21]);
}

#[test]
fn quoted_fences_are_code() {
    let lines = decorate("> ```rust\n> let x = 1;\n> ```\n");
    assert!(lines[0].is_fence && lines[0].in_code);
    assert_eq!(lines[0].conceal, ranges(&[(0, 9)]));
    assert!(lines[1].in_code);
    assert!(lines[1].spans.is_empty());
    assert!(lines[2].is_fence);
    assert_eq!(lines[2].conceal, ranges(&[(0, 5)]));
}

#[test]
fn frontmatter_is_not_scanned_as_prose() {
    let lines = decorate("---\ntitle: \"**not bold**\"\n---\n\n**bold**\n");
    assert!(lines[0].in_frontmatter);
    assert!(lines[1].in_frontmatter);
    assert!(lines[1].spans.is_empty());
    assert!(lines[2].in_frontmatter);
    assert!(!lines[3].in_frontmatter);
    assert_eq!(lines[4].spans, [span(2..6, Syntax::Bold)]);
}

#[test]
fn links_with_balanced_parentheses_hide_their_brackets() {
    let line = &decorate("[label](url(foo))")[0];
    assert_eq!(line.spans, [span(1..6, Syntax::Link)]);
    assert_eq!(line.conceal, [0..1, 6..17]);

    let line = &decorate("![alt](src)")[0];
    assert_eq!(line.spans, [span(2..5, Syntax::Link)]);
    assert_eq!(line.conceal, [0..2, 5..11]);
}

#[test]
fn bracket_heavy_lines_scan_linearly() {
    let source = format!("{}\n", "[".repeat(10_000));
    let buffer = Buffer::new(&source);
    let mut decorator = Decorator::new();
    let lines = decorator.decorate(&buffer, &BTreeSet::new());
    assert_eq!(lines.len(), 2);
    assert!(lines[0].spans.is_empty());
}

#[test]
fn edit_driven_decoration_reuses_the_untouched_note() {
    let mut editor = core_editor::Editor::new("# One\n\ntext\n");
    let mut decorator = Decorator::new();
    let first = decorator
        .decorate(editor.buffer(), &BTreeSet::new())
        .to_vec();
    assert_eq!(first[0].spans, [span(2..5, Syntax::Heading(1))]);
    assert_eq!(first[0].conceal, ranges(&[(0, 2)]));

    editor.set_caret(0);
    assert!(editor.apply(core_editor::Command::SetHeading(2), 0));
    let edit = editor.take_edit().unwrap();
    let lines = decorator.decorate_after_edit(editor.buffer(), &editor.active_lines(), edit);
    assert_eq!(lines[0].spans, [span(3..6, Syntax::Heading(2))]);
    assert!(lines[0].conceal.is_empty());

    editor.set_caret(11);
    assert!(editor.apply(core_editor::Command::Enter, 10));
    let edit = editor.take_edit().unwrap();
    let lines = decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0].spans, [span(3..6, Syntax::Heading(2))]);
    assert_eq!(lines[0].conceal, ranges(&[(0, 3)]));
    assert!(lines[4].spans.is_empty());

    assert!(editor.undo());
    let edit = editor.take_edit().unwrap();
    let lines = decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].spans, [span(3..6, Syntax::Heading(2))]);
    assert_eq!(lines[0].conceal, ranges(&[(0, 3)]));
}

#[test]
fn active_line_refresh_does_not_touch_other_lines() {
    let buffer = Buffer::new("# One\n\n**bold**\n");
    let mut decorator = Decorator::new();
    let lines = decorator.decorate(&buffer, &BTreeSet::new()).to_vec();
    assert_eq!(lines[2].spans, [span(2..6, Syntax::Bold)]);

    let active = BTreeSet::from([2]);
    let lines = decorator.decorate_active(&buffer, &active);
    assert_eq!(lines[2].spans, [span(2..6, Syntax::Bold)]);
    assert!(lines[2].conceal.is_empty());
    assert_eq!(lines[0].conceal, ranges(&[(0, 2)]));
}

#[test]
fn edit_driven_decoration_shifts_after_a_line_is_deleted() {
    let mut editor = core_editor::Editor::new("### A\n\n**b**\n");
    let mut decorator = Decorator::new();
    let first = decorator
        .decorate(editor.buffer(), &BTreeSet::new())
        .to_vec();
    assert_eq!(first[0].spans, [span(4..5, Syntax::Heading(3))]);
    assert_eq!(first[2].spans, [span(2..3, Syntax::Bold)]);

    editor.set_selections(core_editor::Selections::new(vec![
        core_editor::Selection::new(0, 6),
    ]));
    assert!(editor.apply(core_editor::Command::DeleteBackward, 0));
    let edit = editor.take_edit().unwrap();
    assert_eq!(edit.line_delta, -1);
    let lines = decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert_eq!(lines.len(), 3);
    assert!(lines[0].spans.is_empty());
    assert_eq!(lines[1].spans, [span(2..3, Syntax::Bold)]);
}

#[test]
fn edit_driven_decoration_leaves_frontmatter_when_the_block_is_broken() {
    let mut editor = core_editor::Editor::new("---\n**x**\n---\n");
    let mut decorator = Decorator::new();
    let first = decorator
        .decorate(editor.buffer(), &BTreeSet::new())
        .to_vec();
    assert!(first[1].in_frontmatter);
    assert!(first[1].spans.is_empty());

    editor.set_caret(0);
    assert!(editor.apply(core_editor::Command::InsertText("x".into()), 0,));
    assert_eq!(editor.text(), "x---\n**x**\n---\n");
    let edit = editor.take_edit().unwrap();
    let lines = decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert!(!lines[1].in_frontmatter);
    assert_eq!(lines[1].spans, [span(2..3, Syntax::Bold)]);
}

#[test]
fn underscore_emphasis_follows_commonmark_flanking() {
    let line = &decorate("_emphasis_ and snake_case_name")[0];
    assert_eq!(line.spans, [span(1..9, Syntax::Italic)]);
    assert_eq!(line.conceal, [0..1, 9..10]);

    let line = &decorate("snake_case_name")[0];
    assert!(line.spans.is_empty());
    assert!(line.conceal.is_empty());

    let line = &decorate("foo*bar*baz")[0];
    assert_eq!(line.spans, [span(4..7, Syntax::Italic)]);
}

#[test]
fn frontmatter_accepts_trailing_space_and_a_bom() {
    let lines = decorate("\u{feff}--- \n**x**\n---\n");
    assert!(lines[0].in_frontmatter);
    assert!(lines[1].in_frontmatter);
    assert!(lines[1].spans.is_empty());
}

#[test]
fn escaped_multibyte_text_keeps_the_scan_on_boundaries() {
    let line = &decorate("\\é **b**")[0];
    assert_eq!(line.spans, [span(6..7, Syntax::Bold)]);
    assert_eq!(line.conceal, [4..6, 7..9]);
}

#[test]
fn grouped_undo_and_redo_invalidate_the_decoration_cache() {
    let mut editor = core_editor::Editor::new("a\n**old**\nc\nd\n");
    let mut decorator = Decorator::new();
    let first = decorator
        .decorate(editor.buffer(), &BTreeSet::new())
        .to_vec();
    assert_eq!(first[1].spans, [span(2..5, Syntax::Bold)]);
    assert_eq!(first[1].conceal, [0..2, 5..7]);

    editor.set_caret(1);
    assert!(editor.apply(core_editor::Command::InsertText("one\nplain\n".into()), 0,));
    let edit = editor.take_edit().unwrap();
    decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);

    assert!(editor.apply(core_editor::Command::InsertText("x".into()), 100));
    let edit = editor.take_edit().unwrap();
    decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert_eq!(editor.text(), "aone\nplain\nx\n**old**\nc\nd\n");

    assert!(editor.undo());
    assert!(!editor.can_undo(), "both inserts must undo as one group");
    let edit = editor.take_edit().unwrap();
    let lines = decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert_eq!(editor.text(), "a\n**old**\nc\nd\n");
    assert_eq!(lines[1].spans, [span(2..5, Syntax::Bold)]);
    assert_eq!(lines[1].conceal, [0..2, 5..7]);

    assert!(editor.redo());
    let edit = editor.take_edit().unwrap();
    let lines = decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert!(lines[1].spans.is_empty(), "plain must not keep bold spans");
    assert!(lines[1].conceal.is_empty(), "plain must not keep conceal");
    assert_eq!(lines[3].spans, [span(2..5, Syntax::Bold)]);
    assert_eq!(lines[3].conceal, [0..2, 5..7]);
}

#[test]
fn an_unclosed_frontmatter_marker_is_body_text() {
    let lines = decorate("---\n**x**\n");
    assert!(!lines[0].in_frontmatter);
    assert!(!lines[1].in_frontmatter);
    assert_eq!(lines[1].spans, [span(2..3, Syntax::Bold)]);
}

#[test]
fn prose_after_a_quoted_fence_is_decorated() {
    let lines = decorate("> ```\n> code\n\n**bold**\n");
    assert!(lines[0].in_code);
    assert!(lines[1].in_code);
    assert!(!lines[2].in_code);
    assert_eq!(lines[3].spans, [span(2..6, Syntax::Bold)]);
}

#[test]
fn undo_of_a_line_delete_restores_decorations() {
    let mut editor = core_editor::Editor::new("### A\n**b**\n");
    let mut decorator = Decorator::new();
    let first = decorator
        .decorate(editor.buffer(), &BTreeSet::new())
        .to_vec();
    assert_eq!(first[0].spans, [span(4..5, Syntax::Heading(3))]);
    assert_eq!(first[1].spans, [span(2..3, Syntax::Bold)]);

    editor.set_selections(core_editor::Selections::new(vec![
        core_editor::Selection::new(0, 6),
    ]));
    assert!(editor.apply(core_editor::Command::DeleteBackward, 0));
    let edit = editor.take_edit().unwrap();
    decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);

    assert!(editor.undo());
    let edit = editor.take_edit().unwrap();
    let lines = decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert_eq!(lines[0].spans, [span(4..5, Syntax::Heading(3))]);
    assert_eq!(lines[1].spans, [span(2..3, Syntax::Bold)]);
}

#[test]
#[ignore = "benchmark: grouped undo and decoration on a 12.5k-line note"]
fn grouped_undo_of_a_small_typing_group() {
    let mut source = String::with_capacity(12_500 * 12);
    for index in 0..12_500 {
        source.push_str(&format!("line {index}\n"));
    }
    let mut editor = core_editor::Editor::new(&source);
    let mut decorator = Decorator::new();
    decorator.decorate(editor.buffer(), &BTreeSet::new());

    let caret = editor.buffer().line_end(6_000);
    editor.set_caret(caret);
    assert!(editor.apply(core_editor::Command::InsertText("a".into()), 0));
    let edit = editor.take_edit().unwrap();
    decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    assert!(editor.apply(core_editor::Command::InsertText("b".into()), 100));
    let edit = editor.take_edit().unwrap();
    decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);

    let start = Instant::now();
    assert!(editor.undo());
    let edit = editor.take_edit().unwrap();
    decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    let elapsed = start.elapsed();
    assert!(!editor.can_undo(), "the two inserts are one group");

    let limit = if cfg!(debug_assertions) {
        Duration::from_millis(300)
    } else {
        Duration::from_millis(2)
    };
    eprintln!("grouped undo on 12.5k lines: {elapsed:?}");
    assert!(elapsed < limit, "grouped undo took {elapsed:?}");
}

#[test]
#[ignore = "benchmark: Enter at the head of a 12.5k ordered list with incremental decoration"]
fn enter_at_the_head_with_incremental_decoration() {
    let mut source = String::new();
    for index in 1..=12_500 {
        source.push_str(&format!("{index}. item {index}\n"));
    }
    let mut editor = core_editor::Editor::new(&source);
    let mut decorator = Decorator::new();
    decorator.decorate(editor.buffer(), &BTreeSet::new());
    editor.set_caret(editor.buffer().line_end(0));
    let start = Instant::now();
    assert!(editor.apply(core_editor::Command::Enter, 0));
    let edit = editor.take_edit().unwrap();
    if let Some(markers) = editor.take_marker_edit() {
        decorator.decorate_after_marker_edit(editor.buffer(), &BTreeSet::new(), edit, &markers);
    } else {
        decorator.decorate_after_edit(editor.buffer(), &BTreeSet::new(), edit);
    }
    let elapsed = start.elapsed();
    let limit = if cfg!(debug_assertions) {
        Duration::from_secs(3)
    } else {
        // The review target is 5 ms; 8 ms is the hard limit.
        Duration::from_millis(8)
    };
    eprintln!("Enter + incremental decoration on 12.5k ordered lines (target < 5 ms): {elapsed:?}");
    assert!(elapsed < limit, "Enter plus decoration took {elapsed:?}");
}

#[test]
fn marker_edit_relabels_decorations_and_shifts_widened_markers() {
    let mut source = String::new();
    for index in [8, 9, 10] {
        source.push_str(&format!("{index}. **item {index}**\n"));
    }
    let mut editor = core_editor::Editor::new(&source);
    let mut decorator = Decorator::new();
    let first = decorator
        .decorate(editor.buffer(), &BTreeSet::new())
        .to_vec();
    assert_eq!(
        first[0].spans,
        [span(0..2, Syntax::ListMarker), span(5..11, Syntax::Bold)]
    );
    assert_eq!(
        first[1].spans,
        [span(0..2, Syntax::ListMarker), span(5..11, Syntax::Bold)]
    );

    editor.set_caret(editor.buffer().line_end(0));
    assert!(editor.apply(core_editor::Command::Enter, 0));
    assert_eq!(
        editor.text(),
        "8. **item 8**\n9. \n10. **item 9**\n11. **item 10**\n"
    );
    let edit = editor.take_edit().unwrap();
    let markers = editor.take_marker_edit().expect("marker hint");
    let lines =
        decorator.decorate_after_marker_edit(editor.buffer(), &BTreeSet::new(), edit, &markers);
    assert_eq!(
        lines[0].spans,
        [span(0..2, Syntax::ListMarker), span(5..11, Syntax::Bold)]
    );
    assert_eq!(lines[1].spans, [span(0..2, Syntax::ListMarker)]);
    assert_eq!(
        lines[2].spans,
        [span(0..3, Syntax::ListMarker), span(6..12, Syntax::Bold)]
    );
    assert_eq!(
        lines[3].spans,
        [span(0..3, Syntax::ListMarker), span(6..13, Syntax::Bold)]
    );
}
