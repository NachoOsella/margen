use core_review::Rating;
use core_vault::VaultPath;
use core_web::WebCardPrompt;
use rune::{Cursor, El, TextStyle, col, el, icon, row, text};

use crate::{
    WebAppState,
    engine::Action,
    icons,
    render_md::markdown_sized,
    state::Study,
    theme::{RADIUS, RADIUS_LG, TNUM, Theme, Tone, column, scroll},
};

pub(crate) fn view(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let pane = column(narrow).grow(1.0).shrink().min_h(0.0);
    if let Study::Session {
        remaining,
        total,
        revealed,
        ..
    } = &s.study
        && let Some(card) = remaining.front()
    {
        return session(
            s,
            t,
            narrow,
            pane,
            card,
            *total - remaining.len() + 1,
            *total,
            *revealed,
        );
    }
    if let Study::Done(reviewed) = s.study {
        let count = if reviewed == 1 {
            s.t("card reviewed", "tarjeta repasada")
        } else {
            s.t("cards reviewed", "tarjetas repasadas")
        };
        return pane.center().child(
            col()
                .key("study-body")
                .w_full()
                .max_w(360.0)
                .items_center()
                .gap(12.0)
                .child(
                    el().size(56.0, 56.0)
                        .center()
                        .radius(28.0)
                        .fill(t.good.surface)
                        .border(1.0, t.good.border)
                        .child(icon(&icons::CHECK, 26.0).color(t.good.ink)),
                )
                .child(
                    t.title(s.t("Session complete", "Sesión terminada"))
                        .align(rune::Align::Center)
                        .pt(6.0),
                )
                .child(
                    text(format!("{reviewed} {count}"))
                        .font(TextStyle::new(14.0, 500.0).features(TNUM))
                        .color(t.muted),
                )
                .child(
                    t.primary(
                        "study-hub",
                        Some(&icons::ARROW_LEFT),
                        s.t("Back to Study", "Volver a Estudio"),
                    )
                    .w_full()
                    .mt(14.0)
                    .on_press(|s: &mut WebAppState| s.study = Study::Hub),
                ),
        );
    }
    pane.child(scroll("study-body").child(hub(s, t, narrow)))
}

fn hub(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let data = &s.vault.overview;
    let queued = s.vault.queue.len();
    let mut summary = format!(
        "{} {} · {} {}",
        data.due_today,
        if data.due_today == 1 {
            s.t("due", "pendiente")
        } else {
            s.t("due", "pendientes")
        },
        data.new_today,
        if data.new_today == 1 {
            s.t("new", "nueva")
        } else {
            s.t("new", "nuevas")
        },
    );
    if queued == 0 {
        summary = s.t("All caught up", "Todo al día").to_owned();
    }
    let retention = data
        .retention
        .map_or_else(|| "–".to_owned(), |r| format!("{:.0}%", r * 100.0));
    let stats = row()
        .w_full()
        .py(16.0)
        .radius(RADIUS)
        .fill(t.surface)
        .border(1.0, t.line)
        .child(stat(t, s.t("Streak", "Racha"), data.streak.to_string()))
        .child(t.vline())
        .child(stat(t, s.t("Today", "Hoy"), data.reviews_today.to_string()))
        .child(t.vline())
        .child(stat(t, s.t("Retention", "Retención"), retention))
        .child(t.vline())
        .child(stat(t, s.t("Mature", "Maduras"), data.mature.to_string()));
    let mut hub = col()
        .w_full()
        .gap(14.0)
        .pt(if narrow { 24.0 } else { 36.0 })
        .pb(40.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(t.title(s.t("Today", "Hoy")))
                .child(
                    text(summary)
                        .font(TextStyle::new(15.0, 500.0).features(TNUM))
                        .color(t.muted),
                ),
        )
        .child(stats.mt(6.0))
        .child(
            t.enabled(
                t.primary(
                    "start-review",
                    Some(&icons::PLAY),
                    s.t("Start review", "Comenzar repaso"),
                )
                .w_full()
                .on_press_tx(|s: &mut WebAppState, tx| s.start_review(None, tx)),
                queued > 0,
            ),
        );
    if !data.decks.is_empty() {
        let mut list = col().w_full();
        for (i, deck) in data.decks.iter().enumerate() {
            let id = deck.id.clone();
            let ready = deck.due + deck.new_count;
            let detail = format!(
                "{} {} · {} {} · {} {}",
                deck.due,
                s.t("due", "pend."),
                deck.new_count,
                if deck.new_count == 1 {
                    s.t("new", "nueva")
                } else {
                    s.t("new", "nuevas")
                },
                deck.total,
                if deck.total == 1 {
                    s.t("card", "tarjeta")
                } else {
                    s.t("cards", "tarjetas")
                },
            );
            if i > 0 {
                list = list.child(t.line());
            }
            list = list.child(
                t.enabled(
                    t.tactile(
                        row()
                            .key(format!("deck:{}", deck.id))
                            .role("button")
                            .label(deck.title.clone())
                            .w_full()
                            .min_h(60.0)
                            .px(14.0)
                            .gap(12.0)
                            .center_y()
                            .press_scale(0.99)
                            .child(
                                el().size(34.0, 34.0)
                                    .center()
                                    .radius(RADIUS - 1.0)
                                    .fill(t.accent_soft)
                                    .child(icon(&icons::STUDY, 17.0).color(t.accent)),
                            )
                            .child(
                                col()
                                    .w(0.0)
                                    .grow(1.0)
                                    .gap(3.0)
                                    .child(
                                        text(deck.title.trim_start_matches('#').to_owned())
                                            .font(TextStyle::new(15.0, 600.0))
                                            .color(t.ink)
                                            .truncate()
                                            .w_full(),
                                    )
                                    .child(
                                        text(detail)
                                            .font(TextStyle::new(12.0, 400.0).features(TNUM))
                                            .color(t.muted)
                                            .truncate()
                                            .w_full(),
                                    ),
                            )
                            .child(icon(&icons::CHEVRON_RIGHT, 16.0).color(t.faint)),
                    )
                    .on_press_tx(move |s: &mut WebAppState, tx| s.start_review(Some(&id), tx)),
                    ready > 0,
                ),
            );
        }
        hub = hub
            .child(t.eyebrow(s.t("Decks", "Mazos")).pt(14.0))
            .child(group(t, list));
    }
    if !data.exams.is_empty() {
        let today = s.vault.today;
        let mut list = col().w_full();
        for (i, exam) in data.exams.iter().enumerate() {
            let offset = today.map_or(exam.days_left, |today| {
                (exam.target_date - today).whole_days()
            });
            let when = countdown(s, offset);
            let tone = if offset < 0 {
                t.coral
            } else if offset <= 3 {
                t.amber
            } else {
                t.muted
            };
            if i > 0 {
                list = list.child(t.line());
            }
            list = list.child(
                col()
                    .key(format!("exam:{i}"))
                    .w_full()
                    .px(14.0)
                    .py(14.0)
                    .gap(10.0)
                    .child(
                        row()
                            .w_full()
                            .gap(10.0)
                            .center_y()
                            .child(
                                text(exam.name.clone())
                                    .font(TextStyle::new(15.0, 600.0))
                                    .color(t.ink)
                                    .w(0.0)
                                    .grow(1.0)
                                    .truncate(),
                            )
                            .child(
                                text(when)
                                    .font(TextStyle::new(12.0, 600.0).features(TNUM))
                                    .color(tone),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap(12.0)
                            .center_y()
                            .child(
                                t.progress(exam.readiness_pct as f32 / 100.0, 4.0, t.accent)
                                    .w(0.0)
                                    .grow(1.0),
                            )
                            .child(
                                text(format!("{}% {}", exam.readiness_pct, s.t("ready", "listo")))
                                    .font(TextStyle::new(12.0, 500.0).features(TNUM))
                                    .color(t.muted),
                            ),
                    ),
            );
        }
        hub = hub
            .child(t.eyebrow(s.t("Exams", "Exámenes")).pt(14.0))
            .child(group(t, list));
    }
    hub
}

fn group(t: Theme, list: El) -> El {
    list.radius(RADIUS)
        .fill(t.surface)
        .border(1.0, t.line)
        .clip_rounded(RADIUS)
}

fn stat(t: Theme, label: &str, value: String) -> El {
    col()
        .w(0.0)
        .grow(1.0)
        .items_center()
        .gap(4.0)
        .child(
            text(value)
                .font(TextStyle::new(20.0, 680.0).features(TNUM).tracking(-0.3))
                .color(t.ink),
        )
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 500.0))
                .color(t.faint)
                .truncate(),
        )
}

/// "14 days left", "Tomorrow", "Today" or "3 days overdue".
fn countdown(s: &WebAppState, days: i64) -> String {
    match days {
        0 => s.t("Today", "Hoy").to_owned(),
        1 => s.t("Tomorrow", "Mañana").to_owned(),
        -1 => s.t("1 day overdue", "1 día de retraso").to_owned(),
        d if d < 0 => format!("{} {}", -d, s.t("days overdue", "días de retraso")),
        d => format!("{d} {}", s.t("days left", "días restantes")),
    }
}

#[allow(clippy::too_many_arguments)]
fn session(
    s: &WebAppState,
    t: Theme,
    narrow: bool,
    pane: El,
    card: &WebCardPrompt,
    number: usize,
    total: usize,
    revealed: bool,
) -> El {
    let path = VaultPath::new(&card.source_note).expect("the queue uses vault paths");
    let kind = match card.kind_label {
        "Cloze" => s.t("Cloze", "Texto incompleto"),
        "Multiline" => s.t("Multiline", "Multilínea"),
        "Reversed" => s.t("Reversed", "Inversa"),
        "Heading" => s.t("Heading", "Encabezado"),
        _ => s.t("Q&A", "Pregunta y respuesta"),
    };
    let label = s
        .vault
        .index
        .note(&path)
        .map_or(path.file_name(), |note| note.title.as_str())
        .to_owned();
    let busy = s.local_action == Some(Action::Review);
    let source = path.clone();
    let progress = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(format!("{number} / {total}"))
                        .font(TextStyle::new(13.0, 650.0).features(TNUM))
                        .color(t.ink),
                )
                .child(
                    text(format!("{} · {kind}", card.deck.trim_start_matches('#')))
                        .font(TextStyle::new(13.0, 500.0))
                        .color(t.faint)
                        .w(0.0)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    t.enabled(
                        t.ghost("skip", Some(&icons::SKIP), s.t("Skip", "Saltar"))
                            .help(s.t("Skip this card", "Saltar esta tarjeta"))
                            .help_keys(["S"])
                            .h(36.0)
                            .px(10.0)
                            .mr(-10.0)
                            .on_press_tx(|s: &mut WebAppState, tx| s.advance(false, tx)),
                        !busy,
                    ),
                ),
        )
        .child(t.progress(number as f32 / total.max(1) as f32, 3.0, t.accent));
    let mut face = col()
        .w_full()
        .gap(18.0)
        .child(
            t.tactile(
                row()
                    .key("study-source")
                    .role("link")
                    .label(label.clone())
                    .gap(7.0)
                    .h(32.0)
                    .px(8.0)
                    .ml(-8.0)
                    .center_y()
                    .radius(RADIUS - 2.0)
                    .hover_group_pointer()
                    .child(
                        icon(&icons::FILE, 14.0)
                            .color(t.faint)
                            .group_color(t.accent),
                    )
                    .child(
                        text(label)
                            .font(TextStyle::new(13.0, 550.0))
                            .color(t.muted)
                            .group_color(t.accent)
                            .truncate(),
                    ),
            )
            .on_press_tx(move |s: &mut WebAppState, tx| s.open(source.clone(), tx)),
        )
        .child(
            markdown_sized(s, t, &path, &card.front_md, "study-front", 19.0).key("study-question"),
        );
    if revealed {
        face = face
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .pt(4.0)
                    .child(t.line().w(0.0).grow(1.0))
                    .child(
                        text(s.t("Answer", "Respuesta"))
                            .font(TextStyle::new(11.0, 600.0).tracking(0.4))
                            .color(t.faint),
                    )
                    .child(t.line().w(0.0).grow(1.0)),
            )
            .child(markdown_sized(
                s,
                t,
                &path,
                &card.back_md,
                "study-back",
                17.0,
            ));
    }
    // The card takes its content's height above a comfortable minimum and sits centred in the
    // stage, which scrolls when a long card does not fit.
    let surface = col()
        .key("review-card")
        .w_full()
        .min_h(if narrow { 240.0 } else { 280.0 })
        .padding(if narrow { 22.0 } else { 32.0 })
        .radius(RADIUS_LG + 2.0)
        .fill(t.elevated)
        .border(1.0, t.line)
        .box_shadow(t.elevation(6.0, 20.0))
        .child(face);
    let stage = scroll("study-body")
        .key("review-stage")
        .justify_center()
        .child(col().w_full().py(20.0).child(surface));
    let dock = if revealed {
        rating_grid(s, t, card, narrow, busy)
    } else {
        t.primary("reveal", None, s.t("Show answer", "Mostrar respuesta"))
            .help(s.t("Show answer", "Mostrar respuesta"))
            .help_keys([s.t("Space", "Espacio")])
            .help_above()
            .w_full()
            .h(52.0)
            .on_press(|s: &mut WebAppState| s.reveal())
    };
    pane.pt(if narrow { 14.0 } else { 28.0 })
        .pb(if narrow { 14.0 } else { 28.0 })
        .gap(if narrow { 14.0 } else { 20.0 })
        .child(progress)
        .child(stage)
        .child(dock)
}

fn rating_grid(s: &WebAppState, t: Theme, card: &WebCardPrompt, narrow: bool, busy: bool) -> El {
    let ratings: [(&str, &str, Tone); 4] = [
        ("rate-again", s.t("Again", "Otra vez"), t.again),
        ("rate-hard", s.t("Hard", "Difícil"), t.hard),
        ("rate-good", s.t("Good", "Bien"), t.good),
        ("rate-easy", s.t("Easy", "Fácil"), t.easy),
    ];
    let button = |i: usize| {
        let (key, label, tone) = ratings[i];
        let rating = Rating::from_level((i + 1) as u8).expect("four ratings");
        let interval = localized_interval(s, &card.interval_previews[i]);
        let mut out = col()
            .key(key)
            .role("button")
            .label(format!("{label} · {interval}"))
            .help(format!("{label} · {interval}"))
            .help_keys([(i + 1).to_string()])
            .help_above()
            .w(0.0)
            .grow(1.0)
            .h(58.0)
            .center()
            .gap(3.0)
            .radius(RADIUS + 2.0)
            .fill(tone.surface)
            .border(1.0, tone.border)
            .hover_border(tone.ink)
            .cursor(Cursor::Pointer)
            .press_scale(0.97)
            .no_focus_ring()
            .focus_border(tone.ink)
            .child(
                text(label)
                    .font(TextStyle::new(14.0, 650.0))
                    .color(tone.ink)
                    .truncate(),
            )
            .child(
                text(interval)
                    .font(TextStyle::new(12.0, 500.0).features(TNUM))
                    .color(tone.ink)
                    .opacity(0.78),
            )
            .on_press_tx(move |s: &mut WebAppState, tx| s.rate(rating, tx));
        if busy {
            out = out.disabled(true).opacity(0.5);
        }
        out
    };
    if narrow {
        col()
            .w_full()
            .gap(8.0)
            .child(row().w_full().gap(8.0).child(button(0)).child(button(1)))
            .child(row().w_full().gap(8.0).child(button(2)).child(button(3)))
    } else {
        (0..4).fold(row().w_full().gap(10.0), |out, i| out.child(button(i)))
    }
}

fn localized_interval(s: &WebAppState, interval: &str) -> String {
    let split = interval
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(interval.len());
    let (number, unit) = interval.split_at(split);
    let unit = match unit {
        "w" => s.t("w", " sem"),
        "mo" => s.t("mo", " mes"),
        "y" => s.t("y", " a"),
        _ => unit,
    };
    format!("{number}{unit}")
}
