//! Native cards for what the agent does and proposes: the collapsible tool trace, note edit
//! diffs, new-note previews, quiz questions with progressive hints, rubric grades, precached
//! flashcards and the thinking indicator.
//!
//! Every card only reads what it is given and calls the handlers it is passed, so the panel
//! (`view.rs`) owns the state and the strings. Nothing here writes a note: Apply and Create only
//! call back, and the caller validates and writes off the UI thread.
//!
//! The diff card draws `super::diff::NoteDiff` as built by `compute_edit_diff`: its totals, each
//! hunk's `@@` header and its lines.

use core_ai::{
    CreateNoteProposal, EditNoteProposal, GradeLevel, QuizQuestionProposal, StudentGradeProposal,
};
use core_config::MotionPreference;
use rune::{
    Anim, Color, Curve, Easing, El, Icon, Transition, Tx, col, el, icon, row, spacer, text,
};

use super::diff::{DiffLineKind, NoteDiff};
use crate::State;
use crate::icons;
use crate::theme::Theme;
use crate::widgets::{self, Tier};

/// The most diff lines a card draws; a longer diff shows a count of the rest.
const MAX_DIFF_LINES: usize = 400;
/// The most lines of a new note's content a card previews.
const MAX_PREVIEW_LINES: usize = 40;
/// The most characters of a tool step's detail the trace shows.
const MAX_DETAIL_CHARS: usize = 600;

/// Where a proposal stands after the user acted on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalStatus {
    Pending,
    Applied,
    Dismissed,
    /// Applying failed; the message is already localized. The card keeps its actions for a retry.
    Error(String),
}

/// One tool call in the agent's trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolTraceItem {
    pub call_id: String,
    /// The tool's display name, such as `search_vault` or a localized label.
    pub name: String,
    /// One line describing the call, such as the query or the note read.
    pub summary: String,
    /// Optional longer output, shown when the trace is expanded.
    pub detail: Option<String>,
    pub is_error: bool,
    pub in_progress: bool,
}

// ---------------------------------------------------------------------------------------------
// Shared pieces
// ---------------------------------------------------------------------------------------------

fn s(theme: &Theme) -> f32 {
    theme.ui_scale()
}

fn body_font(theme: &Theme) -> rune::TextStyle {
    theme
        .ui_at(13.0 * s(theme), 400.0)
        .lh((19.0 * s(theme)).round())
}

fn small_font(theme: &Theme, weight: f32) -> rune::TextStyle {
    theme
        .ui_at(11.5 * s(theme), weight)
        .lh((15.5 * s(theme)).round())
}

fn title_font(theme: &Theme) -> rune::TextStyle {
    theme
        .ui_at(13.0 * s(theme), 600.0)
        .lh((18.0 * s(theme)).round())
}

fn mono_font(theme: &Theme) -> rune::TextStyle {
    theme.mono_at(11.5 * s(theme)).lh((16.5 * s(theme)).round())
}

fn card(theme: &Theme, key: String) -> El {
    col()
        .key(key)
        .w_full()
        .gap(8.0)
        .padding(10.0)
        .radius(8.0)
        .fill(theme.bg_primary)
        .border(1.0, theme.border)
}

/// An icon badge followed by a title that truncates in a narrow sidebar.
fn card_header(theme: &Theme, glyph: &'static Icon, tint: Color, title: &str) -> El {
    row()
        .w_full()
        .gap(7.0)
        .items_center()
        .child(
            el().size(22.0, 22.0)
                .radius(6.0)
                .center()
                .fill(tint.alpha(if theme.dark { 0.15 } else { 0.12 }))
                .child(icon(glyph, 13.0).color(tint).a11y_hidden()),
        )
        .child(
            text(title.to_owned())
                .role("heading")
                .font(title_font(theme))
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help_when_truncated(title.to_owned()),
        )
}

fn paragraph(theme: &Theme, message: &str, color: Color) -> El {
    text(message.to_owned())
        .font(body_font(theme))
        .color(color)
        .w_full()
        .wrap()
        .selectable(true)
}

fn caption(theme: &Theme, message: &str) -> El {
    text(message.to_owned())
        .font(small_font(theme, 600.0).tracking(0.2))
        .color(theme.text_muted)
        .nowrap()
}

/// A pill with an icon and a label: Applied, Dismissed, Cards added.
fn status_pill(theme: &Theme, key: String, glyph: &'static Icon, label: &str, tint: Color) -> El {
    row()
        .key(key)
        .role("status")
        .label(label)
        .h(22.0)
        .px(8.0)
        .gap(5.0)
        .items_center()
        .radius(11.0)
        .fill(tint.alpha(if theme.dark { 0.14 } else { 0.10 }))
        .child(icon(glyph, 12.0).color(tint).a11y_hidden())
        .child(
            text(label.to_owned())
                .font(small_font(theme, 600.0))
                .color(tint)
                .nowrap(),
        )
}

fn error_banner(theme: &Theme, key: String, message: &str) -> El {
    row()
        .key(key)
        .role("alert")
        .label(message)
        .w_full()
        .gap(6.0)
        .px(8.0)
        .py(6.0)
        .items_start()
        .radius(6.0)
        .fill(theme.text_error.alpha(if theme.dark { 0.12 } else { 0.08 }))
        .child(
            icon(&icons::CALLOUT_DANGER, 13.0)
                .color(theme.text_error)
                .a11y_hidden()
                .mt(2.0),
        )
        .child(
            text(message.to_owned())
                .font(small_font(theme, 500.0))
                .color(theme.text_error)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

/// The note title a path shows: its file name without `.md`.
fn note_title(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name)
}

/// `[[Note]]`, `[[Note|alias]]` or a bare path, as (target, label).
fn citation_target(value: &str) -> (String, String) {
    let value = value.trim();
    if let Some(inner) = value
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
    {
        let (target, alias) = inner
            .split_once('|')
            .map_or((inner, None), |(target, alias)| (target, Some(alias)));
        let target = target.trim().to_owned();
        let label = alias
            .map(|alias| alias.trim().to_owned())
            .unwrap_or_else(|| note_title(target.split('#').next().unwrap_or(&target)).to_owned());
        return (target, label);
    }
    (value.to_owned(), note_title(value).to_owned())
}

/// A pressable `[[link]]` pill that opens a source note.
fn link_pill(
    theme: &Theme,
    key: String,
    target: String,
    label: String,
    on_open: fn(&mut State, &mut Tx, String),
) -> El {
    row()
        .key(key)
        .role("link")
        .label(label.clone())
        .help(target.clone())
        .focusable(true)
        .press_on_return()
        .h(22.0)
        .px(8.0)
        .gap(4.0)
        .items_center()
        .radius(11.0)
        .fill(theme.accent_soft)
        .hover_fill(theme.accent.alpha(0.22))
        .focus_border(theme.text_faint)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| on_open(state, tx, target.clone()))
        .child(icon(&icons::OUTGOING, 11.0).color(theme.link).a11y_hidden())
        .child(
            text(label)
                .font(small_font(theme, 500.0))
                .color(theme.link)
                .max_w(220.0)
                .truncate(),
        )
}

fn sources_row(
    theme: &Theme,
    key: &str,
    label: &str,
    sources: impl Iterator<Item = (String, String)>,
    on_open: fn(&mut State, &mut Tx, String),
) -> Option<El> {
    let pills: Vec<El> = sources
        .enumerate()
        .filter(|(_, (target, _))| !target.is_empty())
        .map(|(index, (target, label))| {
            link_pill(
                theme,
                format!("{key}:source{index}"),
                target,
                label,
                on_open,
            )
        })
        .collect();
    if pills.is_empty() {
        return None;
    }
    Some(
        col()
            .key(format!("{key}:sources"))
            .w_full()
            .gap(5.0)
            .child(caption(theme, label))
            .child(row().w_full().flex_wrap().gap(4.0).children(pills)),
    )
}

/// A bulleted list with a leading glyph per item.
fn glyph_list(
    theme: &Theme,
    key: String,
    items: &[String],
    glyph: &'static Icon,
    tint: Color,
) -> El {
    col()
        .key(key.clone())
        .role("list")
        .w_full()
        .gap(4.0)
        .children(items.iter().enumerate().map(|(index, item)| {
            row()
                .key(format!("{key}:{index}"))
                .role("listitem")
                .label(item.clone())
                .w_full()
                .gap(6.0)
                .items_start()
                .child(
                    el().h(body_font(theme).line_height)
                        .center()
                        .child(icon(glyph, 12.0).color(tint).a11y_hidden()),
                )
                .child(
                    text(item.clone())
                        .font(body_font(theme))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap()
                        .selectable(true),
                )
        }))
}

/// Apply/Dismiss for a pending or failed proposal; a status pill once the user decided.
fn proposal_actions(
    theme: &Theme,
    key: &str,
    status: &ProposalStatus,
    accept: (&str, fn(&mut State, &mut Tx)),
    dismiss: (&str, fn(&mut State)),
    done: (&str, &str),
) -> El {
    match status {
        ProposalStatus::Applied => status_pill(
            theme,
            format!("{key}:status"),
            &icons::CHECK,
            done.0,
            theme.added(),
        ),
        ProposalStatus::Dismissed => status_pill(
            theme,
            format!("{key}:status"),
            &icons::CLOSE,
            done.1,
            theme.text_muted,
        ),
        ProposalStatus::Pending | ProposalStatus::Error(_) => {
            let (accept_label, on_accept) = accept;
            let (dismiss_label, on_dismiss) = dismiss;
            row()
                .key(format!("{key}:actions"))
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    widgets::button_at(
                        theme,
                        &format!("{key}:accept"),
                        accept_label,
                        Tier::Primary,
                        28.0,
                    )
                    .grow(1.0)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| on_accept(state, tx)),
                )
                .child(
                    widgets::button_at(
                        theme,
                        &format!("{key}:dismiss"),
                        dismiss_label,
                        Tier::Ghost,
                        28.0,
                    )
                    .on_press(move |state: &mut State| on_dismiss(state)),
                )
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tool trace
// ---------------------------------------------------------------------------------------------

/// The agent's tool calls as one collapsible row. Collapsed, it shows `summary_label` and the
/// step count; expanded, every step with its state, summary and detail.
pub fn tool_trace_card(
    theme: &Theme,
    key_prefix: &str,
    steps: &[ToolTraceItem],
    expanded: bool,
    summary_label: &str,
    on_toggle: fn(&mut State),
) -> El {
    let key = format!("{key_prefix}:trace");
    let running = steps.iter().any(|step| step.in_progress);
    let failed = steps.iter().filter(|step| step.is_error).count();
    let lead: El = if running {
        el().size(7.0, 7.0)
            .radius(3.5)
            .fill(theme.accent)
            .a11y_hidden()
    } else {
        icon(&icons::TERMINAL, 13.0)
            .color(theme.text_faint)
            .a11y_hidden()
    };
    let mut header = row()
        .key(format!("{key}:toggle"))
        .role("button")
        .label(summary_label)
        .expanded(expanded)
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(28.0)
        .px(8.0)
        .gap(7.0)
        .items_center()
        .radius(6.0)
        .hover_fill(theme.item_hover)
        .focus_border(theme.text_faint)
        .on_press(move |state: &mut State| on_toggle(state))
        .child(
            icon(
                if expanded {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(theme.text_faint)
            .a11y_hidden(),
        )
        .child(lead)
        .child(
            text(summary_label.to_owned())
                .font(small_font(theme, 500.0))
                .color(theme.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if failed > 0 {
        header = header.child(
            icon(&icons::CALLOUT_DANGER, 12.0)
                .color(theme.text_error)
                .a11y_hidden(),
        );
    }
    header = header.child(widgets::count_pill(theme, steps.len()));

    let mut container = col()
        .key(key.clone())
        .w_full()
        .gap(2.0)
        .radius(7.0)
        .fill(theme.bg_secondary.alpha(0.6))
        .border(1.0, theme.border.alpha(0.7))
        .child(header);
    if expanded && !steps.is_empty() {
        let mut list = col()
            .key(format!("{key}:steps"))
            .role("list")
            .w_full()
            .gap(6.0)
            .px(8.0)
            .pb(8.0);
        for step in steps {
            list = list.child(trace_step(theme, &key, step));
        }
        container = container.child(list);
    }
    container
}

fn trace_step(theme: &Theme, key: &str, step: &ToolTraceItem) -> El {
    let step_key = format!("{key}:step:{}", step.call_id);
    let (marker, tint): (El, Color) = if step.in_progress {
        (
            el().size(6.0, 6.0).radius(3.0).fill(theme.accent),
            theme.accent,
        )
    } else if step.is_error {
        (
            icon(&icons::CALLOUT_DANGER, 12.0).color(theme.text_error),
            theme.text_error,
        )
    } else {
        (
            icon(&icons::CHECK, 12.0).color(theme.added()),
            theme.text_muted,
        )
    };
    let mut body = col().grow(1.0).min_w(0.0).gap(2.0).child(
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(
                text(step.name.clone())
                    .font(theme.mono_at(11.0 * s(theme)))
                    .color(tint)
                    .nowrap(),
            )
            .child(
                text(step.summary.clone())
                    .font(small_font(theme, 400.0))
                    .color(theme.text_muted)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate()
                    .help_when_truncated(step.summary.clone()),
            ),
    );
    if let Some(detail) = step
        .detail
        .as_deref()
        .filter(|detail| !detail.trim().is_empty())
    {
        body = body.child(
            text(clip_chars(detail.trim(), MAX_DETAIL_CHARS))
                .key(format!("{step_key}:detail"))
                .font(theme.mono_at(10.5 * s(theme)).lh((15.0 * s(theme)).round()))
                .color(if step.is_error {
                    theme.text_error
                } else {
                    theme.text_faint
                })
                .w_full()
                .wrap()
                .selectable(true),
        );
    }
    row()
        .key(step_key)
        .role("listitem")
        .label(format!("{} {}", step.name, step.summary))
        .w_full()
        .gap(7.0)
        .items_start()
        .child(el().w(14.0).h(16.0).center().a11y_hidden().child(marker))
        .child(body)
}

fn clip_chars(value: &str, max: usize) -> String {
    match value.char_indices().nth(max) {
        Some((index, _)) => format!("{}…", &value[..index]),
        None => value.to_owned(),
    }
}

// ---------------------------------------------------------------------------------------------
// Edit diff
// ---------------------------------------------------------------------------------------------

pub struct DiffCardLabels<'a> {
    pub apply: &'a str,
    pub dismiss: &'a str,
    pub applied: &'a str,
    pub dismissed: &'a str,
    pub open_note: &'a str,
}

/// A proposed edit as a unified diff with its rationale, the note it targets and Apply/Dismiss.
#[allow(clippy::too_many_arguments)]
pub fn edit_diff_card(
    theme: &Theme,
    key_prefix: &str,
    proposal: &EditNoteProposal,
    diff: &NoteDiff,
    status: &ProposalStatus,
    labels: DiffCardLabels<'_>,
    on_apply: fn(&mut State, &mut Tx),
    on_dismiss: fn(&mut State),
    on_open_note: fn(&mut State, &mut Tx, String),
) -> El {
    let key = format!("{key_prefix}:edit");
    let (added, removed) = (diff.added_lines, diff.removed_lines);

    let path = proposal.path.clone();
    let header = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0).child(card_header(
            theme,
            &icons::PENCIL,
            theme.accent,
            note_title(&proposal.path),
        )))
        .child(
            text(format!("+{added}"))
                .font(theme.mono_at(11.0 * s(theme)))
                .color(theme.added())
                .nowrap(),
        )
        .child(
            text(format!("−{removed}"))
                .font(theme.mono_at(11.0 * s(theme)))
                .color(theme.danger)
                .nowrap(),
        )
        .child(
            widgets::icon_button(
                theme,
                &format!("{key}:open"),
                labels.open_note,
                &icons::OUTGOING,
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                on_open_note(state, tx, path.clone())
            }),
        );

    let mut container = card(theme, key.clone())
        .role("group")
        .label(format!("{} {}", labels.apply, proposal.path))
        .child(header)
        .child(
            text(proposal.path.clone())
                .font(theme.mono_at(10.5 * s(theme)))
                .color(theme.text_faint)
                .w_full()
                .truncate()
                .help_when_truncated(proposal.path.clone()),
        );
    if !proposal.rationale.trim().is_empty() {
        container = container.child(paragraph(
            theme,
            proposal.rationale.trim(),
            theme.text_muted,
        ));
    }
    container = container.child(diff_view(theme, &key, diff));
    if let ProposalStatus::Error(message) = status {
        container = container.child(error_banner(theme, format!("{key}:error"), message));
    }
    container.child(proposal_actions(
        theme,
        &key,
        status,
        (labels.apply, on_apply),
        (labels.dismiss, on_dismiss),
        (labels.applied, labels.dismissed),
    ))
}

fn diff_view(theme: &Theme, key: &str, diff: &NoteDiff) -> El {
    let font = || mono_font(theme);
    let gutter = (font().size * 1.2).ceil();
    let mut lines = col().w_full().min_w(0.0);
    let mut drawn = 0usize;
    let total: usize = diff.hunks.iter().map(|hunk| hunk.lines.len()).sum();
    'hunks: for (hunk_index, hunk) in diff.hunks.iter().enumerate() {
        lines = lines.child(
            row()
                .key(format!("{key}:hunk:{hunk_index}"))
                .w_full()
                .h(20.0)
                .px(8.0)
                .items_center()
                .fill(theme.tint)
                .child(
                    text(hunk.header())
                        .font(theme.mono_at(10.5 * s(theme)))
                        .color(theme.text_faint)
                        .nowrap(),
                ),
        );
        for (line_index, line) in hunk.lines.iter().enumerate() {
            if drawn == MAX_DIFF_LINES {
                break 'hunks;
            }
            drawn += 1;
            let (sign, ink, fill) = match line.kind {
                DiffLineKind::Added => (
                    "+",
                    theme.added(),
                    theme.added().alpha(if theme.dark { 0.13 } else { 0.10 }),
                ),
                DiffLineKind::Removed => (
                    "−",
                    theme.danger,
                    theme.danger.alpha(if theme.dark { 0.13 } else { 0.08 }),
                ),
                DiffLineKind::Context => (" ", theme.text_faint, Color::TRANSPARENT),
            };
            let content = line.text.trim_end_matches(['\n', '\r']);
            lines = lines.child(
                row()
                    .key(format!("{key}:diff:{hunk_index}:{line_index}"))
                    .w_full()
                    .items_start()
                    .fill(fill)
                    .child(
                        text(sign)
                            .font(font())
                            .color(ink)
                            .w(gutter)
                            .pl(4.0)
                            .a11y_hidden(),
                    )
                    .child(
                        text(if content.is_empty() { " " } else { content }.to_owned())
                            .font(font())
                            .color(if matches!(line.kind, DiffLineKind::Context) {
                                theme.text_muted
                            } else {
                                theme.text_normal
                            })
                            .grow(1.0)
                            .min_w(0.0)
                            .pr(6.0)
                            .wrap()
                            .selectable(true),
                    ),
            );
        }
    }
    if total > drawn {
        lines = lines.child(
            text(format!("… +{}", total - drawn))
                .font(font())
                .color(theme.text_faint)
                .px(8.0)
                .py(3.0),
        );
    }
    el().key(format!("{key}:diff"))
        .w_full()
        .py(4.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(theme.code_bg)
        .border(1.0, theme.border.alpha(0.8))
        .child(lines)
}

// ---------------------------------------------------------------------------------------------
// Create note
// ---------------------------------------------------------------------------------------------

pub struct CreateNoteLabels<'a> {
    pub create: &'a str,
    pub dismiss: &'a str,
    pub created: &'a str,
    pub dismissed: &'a str,
}

/// A proposed new note: its path, rationale, a preview of its Markdown and Create/Dismiss.
pub fn create_note_card(
    theme: &Theme,
    key_prefix: &str,
    proposal: &CreateNoteProposal,
    status: &ProposalStatus,
    labels: CreateNoteLabels<'_>,
    on_create: fn(&mut State, &mut Tx),
    on_dismiss: fn(&mut State),
) -> El {
    let key = format!("{key_prefix}:create");
    let mut container = card(theme, key.clone())
        .role("group")
        .label(format!("{} {}", labels.create, proposal.path))
        .child(card_header(
            theme,
            &icons::FILE_PLUS,
            theme.added(),
            note_title(&proposal.path),
        ))
        .child(
            text(proposal.path.clone())
                .font(theme.mono_at(10.5 * s(theme)))
                .color(theme.text_faint)
                .w_full()
                .truncate()
                .help_when_truncated(proposal.path.clone()),
        );
    if !proposal.rationale.trim().is_empty() {
        container = container.child(paragraph(
            theme,
            proposal.rationale.trim(),
            theme.text_muted,
        ));
    }
    let total = proposal.content.lines().count();
    let mut preview: String = proposal
        .content
        .lines()
        .take(MAX_PREVIEW_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if total > MAX_PREVIEW_LINES {
        preview.push_str(&format!("\n… +{}", total - MAX_PREVIEW_LINES));
    }
    container = container.child(
        el().key(format!("{key}:preview"))
            .w_full()
            .px(10.0)
            .py(8.0)
            .radius(6.0)
            .fill(theme.code_bg)
            .border(1.0, theme.border.alpha(0.8))
            .child(
                text(preview)
                    .font(mono_font(theme))
                    .color(theme.text_normal)
                    .w_full()
                    .wrap()
                    .selectable(true),
            ),
    );
    if let ProposalStatus::Error(message) = status {
        container = container.child(error_banner(theme, format!("{key}:error"), message));
    }
    container.child(proposal_actions(
        theme,
        &key,
        status,
        (labels.create, on_create),
        (labels.dismiss, on_dismiss),
        (labels.created, labels.dismissed),
    ))
}

// ---------------------------------------------------------------------------------------------
// Quiz question
// ---------------------------------------------------------------------------------------------

pub struct QuizCardLabels<'a> {
    pub title: &'a str,
    pub sources: &'a str,
    /// The reveal button's text, already filled in (for example "Show hint 2 of 3").
    pub hint_button: String,
}

/// A practice question with the hints revealed so far, a button for the next one, and the
/// source notes it is grounded in. The rubric stays hidden: the grade card shows it.
pub fn quiz_question_card(
    theme: &Theme,
    key_prefix: &str,
    proposal: &QuizQuestionProposal,
    revealed_hints: usize,
    labels: QuizCardLabels<'_>,
    on_reveal_hint: fn(&mut State),
    on_open_wikilink: fn(&mut State, &mut Tx, String),
) -> El {
    let key = format!("{key_prefix}:quiz");
    let revealed = revealed_hints.min(proposal.hints.len());
    let mut container = card(theme, key.clone())
        .role("group")
        .label(labels.title)
        .border(1.0, theme.accent.alpha(0.35))
        .child(card_header(theme, &icons::HELP, theme.accent, labels.title))
        .child(
            text(proposal.question.trim().to_owned())
                .key(format!("{key}:question"))
                .font(
                    theme
                        .ui_at(14.0 * s(theme), 500.0)
                        .lh((20.0 * s(theme)).round()),
                )
                .color(theme.text_normal)
                .w_full()
                .wrap()
                .selectable(true),
        );
    if revealed > 0 {
        let tint = crate::reading::callout_style(theme, "tip").0;
        let mut hints = col()
            .key(format!("{key}:hints"))
            .role("list")
            .w_full()
            .gap(5.0);
        for (index, hint) in proposal.hints.iter().take(revealed).enumerate() {
            hints = hints.child(
                row()
                    .key(format!("{key}:hint{index}"))
                    .role("listitem")
                    .label(hint.clone())
                    .w_full()
                    .gap(7.0)
                    .items_start()
                    .px(8.0)
                    .py(6.0)
                    .radius(6.0)
                    .fill(crate::reading::callout_wash(theme, tint))
                    .border_sides([0.0, 0.0, 0.0, 2.0], tint.alpha(0.6))
                    .child(
                        text(format!("{}", index + 1))
                            .font(small_font(theme, 700.0))
                            .color(tint)
                            .nowrap(),
                    )
                    .child(
                        text(hint.clone())
                            .font(body_font(theme))
                            .color(theme.text_normal)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap()
                            .selectable(true),
                    ),
            );
        }
        container = container.child(hints);
    }
    if revealed < proposal.hints.len() {
        container = container.child(
            row()
                .w_full()
                .child(
                    widgets::button_at(
                        theme,
                        &format!("{key}:hint"),
                        &labels.hint_button,
                        Tier::Secondary,
                        26.0,
                    )
                    .on_press(move |state: &mut State| on_reveal_hint(state)),
                )
                .child(spacer()),
        );
    }
    if let Some(sources) = sources_row(
        theme,
        &key,
        labels.sources,
        proposal
            .source_paths
            .iter()
            .map(|path| citation_target(path)),
        on_open_wikilink,
    ) {
        container = container.child(sources);
    }
    container
}

// ---------------------------------------------------------------------------------------------
// Grade
// ---------------------------------------------------------------------------------------------

pub struct GradeCardLabels<'a> {
    pub title: &'a str,
    /// The localized grade level, shown in the score badge (for example "Good").
    pub score_label: &'a str,
    pub strengths: &'a str,
    pub gaps: &'a str,
    pub sources: &'a str,
    /// The gap-cards button's text, already filled in (for example "Create 3 flashcards").
    pub create_cards: String,
    pub cards_added: &'a str,
}

/// The tint a grade level draws in.
pub fn grade_tint(theme: &Theme, level: GradeLevel) -> Color {
    match level {
        GradeLevel::Excellent => theme.added(),
        GradeLevel::Good => theme.accent,
        GradeLevel::Partial => theme.warning,
        GradeLevel::Insufficient => theme.danger,
    }
}

/// A rubric grade: the level, strengths, gaps, cited notes, and a button that queues
/// flashcards for the gaps.
pub fn student_grade_card(
    theme: &Theme,
    key_prefix: &str,
    proposal: &StudentGradeProposal,
    cards_queued: bool,
    labels: GradeCardLabels<'_>,
    on_create_gap_cards: fn(&mut State),
    on_open_wikilink: fn(&mut State, &mut Tx, String),
) -> El {
    let key = format!("{key_prefix}:grade");
    let tint = grade_tint(theme, proposal.score_level);
    let header = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0).child(card_header(
            theme,
            &icons::CARDS,
            tint,
            labels.title,
        )))
        .child(status_pill(
            theme,
            format!("{key}:score"),
            &icons::SPARKLE,
            labels.score_label,
            tint,
        ));
    let mut container = card(theme, key.clone())
        .role("group")
        .label(format!("{} {}", labels.title, labels.score_label))
        .border(1.0, tint.alpha(0.35))
        .child(header);
    if !proposal.strengths.is_empty() {
        container = container.child(
            col()
                .w_full()
                .gap(4.0)
                .child(caption(theme, labels.strengths))
                .child(glyph_list(
                    theme,
                    format!("{key}:strengths"),
                    &proposal.strengths,
                    &icons::CHECK,
                    theme.added(),
                )),
        );
    }
    if !proposal.gaps.is_empty() {
        container = container.child(
            col()
                .w_full()
                .gap(4.0)
                .child(caption(theme, labels.gaps))
                .child(glyph_list(
                    theme,
                    format!("{key}:gaps"),
                    &proposal.gaps,
                    &icons::CALLOUT_WARNING,
                    theme.warning,
                )),
        );
    }
    if let Some(sources) = sources_row(
        theme,
        &key,
        labels.sources,
        proposal
            .citations
            .iter()
            .map(|citation| citation_target(citation)),
        on_open_wikilink,
    ) {
        container = container.child(sources);
    }
    if cards_queued {
        container = container.child(status_pill(
            theme,
            format!("{key}:cards-status"),
            &icons::CHECK,
            labels.cards_added,
            theme.added(),
        ));
    } else if !proposal.suggested_cards.is_empty() {
        container = container.child(
            widgets::button_at(
                theme,
                &format!("{key}:cards"),
                &labels.create_cards,
                Tier::Primary,
                28.0,
            )
            .w_full()
            .on_press(move |state: &mut State| on_create_gap_cards(state)),
        );
    }
    container
}

// ---------------------------------------------------------------------------------------------
// Flashcards
// ---------------------------------------------------------------------------------------------

/// What a flashcard card shows. `rendered_markdown` is computed once when the proposal arrives
/// (from `SuggestedFlashcard::to_study_markdown`), never during a frame.
pub struct PrecachedCardView<'a> {
    pub index: usize,
    pub source_path: &'a str,
    pub kind_label: &'a str,
    pub include_label: &'a str,
    pub rendered_markdown: &'a str,
    pub selected: bool,
}

/// One proposed flashcard with its include checkbox, kind, source and study Markdown.
pub fn flashcard_proposal_card(
    theme: &Theme,
    key_prefix: &str,
    card: PrecachedCardView<'_>,
    on_toggle: fn(&mut State, usize),
) -> El {
    let index = card.index;
    let key = format!("{key_prefix}:card:{index}");
    let selected = card.selected;
    let checkbox = el()
        .key(format!("{key}:toggle"))
        .role("checkbox")
        .label(card.include_label)
        .checked(selected)
        .focusable(true)
        .press_on_return()
        .size(16.0, 16.0)
        .mt(1.0)
        .center()
        .radius(4.0)
        .fill(if selected {
            theme.accent
        } else {
            theme.input_bg
        })
        .border(
            1.0,
            if selected {
                theme.accent
            } else {
                theme.text_faint
            },
        )
        .focus_border(theme.text_normal)
        .on_press(move |state: &mut State| on_toggle(state, index))
        .child(if selected {
            icon(&icons::CHECK, 12.0).color(theme.on_accent)
        } else {
            el()
        });
    let mut meta = row().w_full().gap(6.0).items_center().child(
        el().px(5.0)
            .h(15.0)
            .center()
            .radius(4.0)
            .fill(theme.md.tag_bg)
            .child(
                text(card.kind_label.to_owned())
                    .font(theme.ui_at(10.5 * s(theme), 600.0).lh(13.0))
                    .color(theme.md.tag)
                    .nowrap(),
            ),
    );
    if !card.source_path.is_empty() {
        meta = meta.child(
            text(note_title(card.source_path).to_owned())
                .font(small_font(theme, 400.0))
                .color(theme.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help_when_truncated(card.source_path.to_owned()),
        );
    }
    row()
        .key(key.clone())
        .w_full()
        .gap(8.0)
        .px(8.0)
        .py(7.0)
        .items_start()
        .radius(7.0)
        .fill(theme.bg_primary)
        .border(
            1.0,
            if selected {
                theme.accent.alpha(0.35)
            } else {
                theme.border
            },
        )
        .opacity(if selected { 1.0 } else { 0.6 })
        .child(checkbox)
        .child(
            col().grow(1.0).min_w(0.0).gap(4.0).child(meta).child(
                text(card.rendered_markdown.to_owned())
                    .key(format!("{key}:preview"))
                    .font(theme.mono_at(12.0 * s(theme)))
                    .color(theme.text_normal)
                    .w_full()
                    .wrap()
                    .selectable(true),
            ),
        )
}

// ---------------------------------------------------------------------------------------------
// Thinking indicator
// ---------------------------------------------------------------------------------------------

/// Three dots and a label while the model works.
///
/// With `Full` motion the dots fade in one after another when the indicator mounts; `Reduced`
/// fades the whole row in briefly; `Off` draws it at once. The dots step down in opacity so the
/// row reads as in progress even without motion.
pub fn thinking_indicator(
    theme: &Theme,
    key_prefix: &str,
    label: &str,
    motion: MotionPreference,
) -> El {
    let key = format!("{key_prefix}:thinking");
    let mut dots = row().gap(4.0).items_center().a11y_hidden();
    for (index, opacity) in [1.0_f32, 0.7, 0.4].into_iter().enumerate() {
        let mut dot = el()
            .key(format!("{key}:dot{index}"))
            .size(6.0, 6.0)
            .radius(3.0)
            .fill(theme.accent)
            .opacity(opacity);
        if motion == MotionPreference::Full {
            let enter = 0.18 + 0.16 * index as f32;
            dot = dot
                .animated_changes()
                .transition(Transition::opacity())
                .transition_motion(
                    Anim::new(Curve::tween(enter, Easing::EASE_OUT)),
                    Anim::new(Curve::tween(0.08, Easing::EASE_IN)),
                );
        }
        dots = dots.child(dot);
    }
    let indicator = row()
        .key(key)
        .role("status")
        .label(label)
        .w_full()
        .px(4.0)
        .py(6.0)
        .gap(8.0)
        .items_center()
        .child(dots)
        .child(
            text(label.to_owned())
                .font(
                    theme
                        .ui_at(12.5 * s(theme), 400.0)
                        .lh((17.0 * s(theme)).round()),
                )
                .color(theme.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    match motion {
        // Full animates per dot above; Reduced and Off take the shared popover policy.
        MotionPreference::Full => indicator,
        MotionPreference::Reduced | MotionPreference::Off => {
            crate::motion::popover_with(indicator, motion)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citations_unwrap_wikilinks() {
        assert_eq!(
            citation_target("[[Biology/Cells]]"),
            ("Biology/Cells".to_owned(), "Cells".to_owned())
        );
        assert_eq!(
            citation_target("[[Cells#Membrane|membrane]]"),
            ("Cells#Membrane".to_owned(), "membrane".to_owned())
        );
        assert_eq!(
            citation_target("Folder/Note.md"),
            ("Folder/Note.md".to_owned(), "Note".to_owned())
        );
    }

    #[test]
    fn clip_respects_char_boundaries() {
        assert_eq!(clip_chars("ñandú", 3), "ñan…");
        assert_eq!(clip_chars("abc", 5), "abc");
    }
}
