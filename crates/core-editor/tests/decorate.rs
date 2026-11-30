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
    assert_eq!(lines[0].spans, [span(2..8, Syntax::Heading(1))]);
    assert_eq!(lines[0].conceal, ranges(&[(0, 2)]));
    assert!(lines[1].spans.is_empty());
    assert!(lines[2].spans.is_empty());
    assert!(lines[2].conceal.is_empty());
}

#[test]
fn active_lines_keep_their_markers() {
    let lines = decorate_active("# Título\n**fuerte**\n", &[0, 1]);
    assert_eq!(lines[0].spans, [span(2..8, Syntax::Heading(1))]);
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
    assert_eq!(line.conceal, ranges(&[(9, 23)]));
}

#[test]
fn wikilinks_conceal_brackets_and_the_target_when_aliased() {
    let line = &decorate("See [[Note]] here")[0];
    assert_eq!(line.spans, [span(6..10, Syntax::WikiLink)]);
    assert_eq!(line.conceal, [4..6, 10..12]);

    let line = &decorate("[[Note|alias]]")[0];
    assert_eq!(line.spans, [span(7..12, Syntax::WikiLink)]);
    assert_eq!(line.conceal, [0..2, 2..7, 12..14]);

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
    assert_eq!(line.spans, [span(9..14, Syntax::Bold)]);
    assert_eq!(line.conceal, [7..9, 14..16]);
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
#[ignore = "benchmark: decorating a 10k-line note"]
fn decorate_ten_thousand_lines() {
    let source = synthetic_note(10_000);
    let buffer = Buffer::new(&source);
    let mut decorator = Decorator::new();
    let active = BTreeSet::new();

    let start = Instant::now();
    let lines = decorator.decorate(&buffer, &active);
    let cold = start.elapsed();
    assert_eq!(lines.len(), buffer.line_count());

    let start = Instant::now();
    decorator.decorate(&buffer, &active);
    let unchanged = start.elapsed();

    let edited = Buffer::new(&source.replace(
        "Plain line 9990 with more text to scan.",
        "Plain **line** 9990 edited.",
    ));
    let start = Instant::now();
    let lines = decorator.decorate(&edited, &active);
    let tail_edit = start.elapsed();
    assert_eq!(lines.len(), edited.line_count());

    eprintln!(
        "10k-line decoration: cold {cold:?}, unchanged {unchanged:?}, tail edit {tail_edit:?}"
    );
    assert!(
        cold < Duration::from_secs(3),
        "cold decoration took {cold:?}"
    );
    assert!(
        tail_edit < Duration::from_secs(1),
        "tail edit took {tail_edit:?}"
    );
}
