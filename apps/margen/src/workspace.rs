//! The workspace: tab strip, view header, and the mocked reading view of `active-projects`.
//!
//! The note is hardcoded as Rune elements for now. The Markdown parser and the editor replace it
//! once the vault is wired.

use rune::{Color, Current, El, ScrollSpec, Span, col, el, rich, row, text};

use crate::icons;
use crate::statusbar;
use crate::theme::{self, READABLE_WIDTH, Theme};
use crate::widgets::icon_button;

const PARAGRAPH: &str = "Work with forward momentum. A file lands here if it has an active status: in frontmatter (drafting, outlining, writing, in-progress, pitched) or it lives in a work-in-progress folder and was modified inside the stalled window.";
const LEGEND: &str = "Legend: △ = flagged in stalled.md too (declared active but untouched past the cutoff). None this pass.";

pub fn view(theme: &Theme) -> El {
    col()
        .key("workspace")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .fill(theme.bg_primary)
        .child(tab_strip(theme))
        .child(view_header(theme))
        .child(note(theme))
        .child(statusbar::view(theme))
}

fn tab_strip(theme: &Theme) -> El {
    row()
        .key("tab-strip")
        .role("tablist")
        .label("Open notes")
        .w_full()
        .h(40.0)
        .fill(theme.bg_secondary)
        .child(
            row()
                .key("tab-active-projects")
                .role("tab")
                .label("active-projects")
                .focusable(true)
                .current(Current::Page)
                .w(160.0)
                .h_full()
                .corners([8.0, 8.0, 0.0, 0.0])
                .fill(theme.tab_active)
                .pl(14.0)
                .pr(8.0)
                .gap(6.0)
                .items_center()
                .child(
                    text("active-projects")
                        .font(theme::ui(400.0))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    el().key("tab-close")
                        .role("button")
                        .label("Close active-projects")
                        .focusable(true)
                        .size(20.0, 20.0)
                        .radius(3.0)
                        .center()
                        .fill(Color::TRANSPARENT)
                        .hover_fill(theme.item_hover)
                        .child(rune::icon(&icons::CLOSE, 14.0).color(theme.text_faint)),
                ),
        )
        .child(
            icon_button(theme, "new-tab", "New tab", &icons::PLUS)
                .size(28.0, 28.0)
                .ml(4.0),
        )
}

fn view_header(theme: &Theme) -> El {
    let crumb = |label: &str, color| text(label).font(theme::ui(400.0)).color(color).nowrap();
    row()
        .key("view-header")
        .w_full()
        .h(40.0)
        .px(4.0)
        .fill(theme.bg_primary)
        .items_center()
        .child(
            row()
                .w(110.0)
                .gap(2.0)
                .items_center()
                .child(icon_button(theme, "nav-back", "Back", &icons::ARROW_LEFT).size(24.0, 24.0))
                .child(
                    icon_button(theme, "nav-forward", "Forward", &icons::ARROW_RIGHT)
                        .size(24.0, 24.0),
                ),
        )
        .child(
            row()
                .grow(1.0)
                .gap(6.0)
                .items_center()
                .justify_center()
                .child(crumb("index", theme.text_muted))
                .child(crumb("/", theme.text_faint))
                .child(crumb("active-projects", theme.text_muted)),
        )
        .child(
            row()
                .w(110.0)
                .gap(2.0)
                .items_center()
                .justify_end()
                .child(
                    icon_button(theme, "reading-mode", "Reading view", &icons::BOOK_OPEN)
                        .size(24.0, 24.0),
                )
                .child(
                    icon_button(theme, "view-more", "More options", &icons::MORE).size(24.0, 24.0),
                ),
        )
}

fn note(theme: &Theme) -> El {
    col()
        .key("note-viewport")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(32.0)
        .pt(12.0)
        .pb(16.0)
        .items_center()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(note_content(theme))
}

fn note_content(theme: &Theme) -> El {
    let mut content = col()
        .key("note-content")
        .w_full()
        .max_w(READABLE_WIDTH)
        .pb(64.0)
        .child(
            text("active-projects")
                .key("note-title")
                .font(theme::h1())
                .color(theme.text_normal),
        )
        .child(
            text("Active Projects")
                .font(theme::h1())
                .color(theme.text_normal)
                .mt(10.0),
        )
        .child(
            rich(
                PARAGRAPH,
                code_spans(
                    PARAGRAPH,
                    &[
                        "status:",
                        "drafting",
                        "outlining",
                        "writing",
                        "in-progress",
                        "pitched",
                    ],
                    theme,
                ),
            )
            .font(theme::note(400.0))
            .color(theme.text_normal)
            .w_full()
            .mt(8.0),
        );

    content = content.child(
        row()
            .key("note-quote")
            .w_full()
            .mt(24.0)
            .border_sides([0.0, 0.0, 0.0, 2.0], theme.accent)
            .pl(14.0)
            .py(2.0)
            .child(
                col()
                    .w_full()
                    .gap(2.0)
                    .child(
                        text("Regenerated: 2026-08-12 · Threshold: 30 days · Cutoff: 2026-07-13")
                            .font(theme::quote())
                            .color(theme.text_muted)
                            .w_full(),
                    )
                    .child(
                        rich(LEGEND, code_spans(LEGEND, &["stalled.md"], theme))
                            .font(theme::quote())
                            .color(theme.text_muted)
                            .w_full(),
                    ),
            ),
    );

    content = content
        .child(
            text("Writing / Pitches")
                .font(theme::h2())
                .color(theme.text_normal)
                .mt(30.0)
                .mb(12.0),
        )
        .child(pitches_table(theme))
        .child(
            text("Daily practice")
                .font(theme::h2())
                .color(theme.text_normal)
                .mt(36.0)
                .mb(12.0),
        )
        .child(daily_table(theme));

    content
}

struct Pitch {
    note: &'static str,
    status: &'static str,
    publication: &'static str,
    date: &'static str,
    notes: &'static str,
    links: &'static [&'static str],
    codes: &'static [&'static str],
}

const PITCHES: &[Pitch] = &[
    Pitch {
        note: "Local LLMs make note-taking private again",
        status: "drafting",
        publication: "",
        date: "2026-07-19",
        notes: "Draft in progress. Related to Self-hosting is a design problem and The productivity workflow after infinite context.",
        links: &[
            "Self-hosting is a design problem",
            "The productivity workflow after infinite context",
        ],
        codes: &[],
    },
    Pitch {
        note: "Self-hosting is a design problem",
        status: "drafting",
        publication: "Increment",
        date: "2026-07-19",
        notes: "Working title: \"The install screen is the product.\"",
        links: &[],
        codes: &[],
    },
    Pitch {
        note: "Open source design tools grew up in 2026",
        status: "outlining",
        publication: "Fast Company",
        date: "2026-07-19",
        notes: "Working title: \"The open source design stack is real now.\"",
        links: &[],
        codes: &[],
    },
    Pitch {
        note: "Why designers should ship their own tools",
        status: "outlining",
        publication: "A List Apart",
        date: "2026-07-19",
        notes: "Working title: \"The two evening tool.\"",
        links: &[],
        codes: &[],
    },
    Pitch {
        note: "The productivity workflow after infinite context",
        status: "pitched",
        publication: "Ars Technica",
        date: "2026-07-19",
        notes: "Already pitched — waiting on response? Confirm and move to shipped / archived if resolved.",
        links: &[],
        codes: &["shipped", "archived"],
    },
];

const DAILY: &[(&str, &str)] = &[
    (
        "2026-08-12",
        "Regenerated the dashboards, read the review frame again.",
    ),
    ("2026-08-11", "Two paragraphs drafted, both cut by evening."),
    ("2026-08-10", "Walk, install screen sketch, no feed."),
    ("2026-07-19", "Started the practice. Five lines minimum."),
];

fn pitches_table(theme: &Theme) -> El {
    let widths = [0.24, 0.13, 0.15, 0.14, 0.34];
    let headers = ["Note", "Status", "Publication", "Last touched", "Notes"];
    let mut table = col()
        .key("pitches-table")
        .w_full()
        .border(1.0, theme.border)
        .fill(theme.bg_primary);

    let mut head = row().w_full();
    for (i, label) in headers.iter().enumerate() {
        head = head.child(cell(
            theme,
            widths[i],
            i + 1 != headers.len(),
            true,
            text(*label)
                .font(theme::table(500.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        ));
    }
    table = table.child(head);

    for (r, pitch) in PITCHES.iter().enumerate() {
        let last = r + 1 == PITCHES.len();
        let mut line = row().w_full();
        line = line.child(cell(
            theme,
            widths[0],
            true,
            last,
            link_text(pitch.note, pitch.note, theme).font(theme::table(400.0)),
        ));
        line = line.child(cell(
            theme,
            widths[1],
            true,
            last,
            text(pitch.status)
                .font(theme::table(400.0))
                .color(theme.text_muted)
                .w_full()
                .truncate(),
        ));
        line = line.child(cell(
            theme,
            widths[2],
            true,
            last,
            text(pitch.publication)
                .font(theme::table(400.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        ));
        line = line.child(cell(
            theme,
            widths[3],
            true,
            last,
            text(pitch.date)
                .font(theme::table(400.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        ));
        line = line.child(cell(
            theme,
            widths[4],
            false,
            last,
            marked_text(pitch.notes, pitch.links, pitch.codes, theme).font(theme::table(400.0)),
        ));
        table = table.child(line);
    }
    table
}

fn daily_table(theme: &Theme) -> El {
    let widths = [0.35, 0.18, 0.47];
    let headers = ["Note", "Last touched", "Notes"];
    let mut table = col()
        .key("daily-table")
        .w_full()
        .border(1.0, theme.border)
        .fill(theme.bg_primary);

    let mut head = row().w_full();
    for (i, label) in headers.iter().enumerate() {
        head = head.child(cell(
            theme,
            widths[i],
            i + 1 != headers.len(),
            true,
            text(*label)
                .font(theme::table(500.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        ));
    }
    table = table.child(head);

    for (r, (note, body)) in DAILY.iter().enumerate() {
        let last = r + 1 == DAILY.len();
        let mut line = row().w_full();
        line = line
            .child(cell(
                theme,
                widths[0],
                true,
                last,
                link_text(note, note, theme).font(theme::table(400.0)),
            ))
            .child(cell(
                theme,
                widths[1],
                true,
                last,
                text(*note)
                    .font(theme::table(400.0))
                    .color(theme.text_muted)
                    .w_full()
                    .wrap(),
            ))
            .child(cell(
                theme,
                widths[2],
                false,
                last,
                text(*body)
                    .font(theme::table(400.0))
                    .color(theme.text_normal)
                    .w_full(),
            ));
        table = table.child(line);
    }
    table
}

fn cell(theme: &Theme, width: f32, right: bool, bottom: bool, child: El) -> El {
    el().w_frac(width)
        .px(9.0)
        .py(6.0)
        .border_sides(
            [
                0.0,
                if right { 1.0 } else { 0.0 },
                if bottom { 1.0 } else { 0.0 },
                0.0,
            ],
            theme.border,
        )
        .child(child)
}

fn code_spans(content: &str, needles: &[&str], theme: &Theme) -> Vec<Span> {
    let mut spans = Vec::new();
    for needle in needles {
        if let Some(start) = content.find(needle) {
            spans.push(
                Span::new(start, start + needle.len())
                    .mono()
                    .color(theme.link)
                    .bg(theme.item_hover, 2.0),
            );
        }
    }
    spans.sort_by_key(|span| span.start);
    spans
}

fn link_text(content: &str, link: &str, theme: &Theme) -> El {
    let spans = content
        .find(link)
        .map(|start| {
            vec![
                Span::new(start, start + link.len())
                    .color(theme.link)
                    .underline(theme.link),
            ]
        })
        .unwrap_or_default();
    rich(content, spans).w_full().color(theme.link)
}

fn marked_text(content: &str, links: &[&str], codes: &[&str], theme: &Theme) -> El {
    let mut spans = Vec::new();
    for link in links {
        if let Some(start) = content.find(link) {
            spans.push(
                Span::new(start, start + link.len())
                    .color(theme.link)
                    .underline(theme.link),
            );
        }
    }
    for code in codes {
        if let Some(start) = content.find(code) {
            spans.push(
                Span::new(start, start + code.len())
                    .mono()
                    .color(theme.link)
                    .bg(theme.item_hover, 2.0),
            );
        }
    }
    spans.sort_by_key(|span| span.start);
    rich(content, spans).w_full().color(theme.text_normal)
}
