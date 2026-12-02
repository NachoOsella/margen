use core_review::Rating;
use core_vault::VaultPath;
use rune::{El, TextStyle, col, row, text};

use crate::{
    WebAppState,
    engine::Action,
    render_md::markdown,
    state::Study,
    theme::{Theme, scroll},
};

pub(crate) fn view(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let mut pane = col()
        .w_full()
        .max_w(760.0)
        .grow(1.0)
        .shrink()
        .px(if narrow { 20.0 } else { 36.0 });
    if let Study::Session {
        remaining,
        total,
        revealed,
        ..
    } = &s.study
        && let Some(card) = remaining.front()
    {
        let path = VaultPath::new(&card.source_note).expect("the queue uses vault paths");
        let kind = match card.kind_label {
            "Cloze" => s.t("Cloze", "Texto incompleto"),
            "Multiline" => s.t("Multiline", "Multilínea"),
            "Reversed" => s.t("Reversed", "Inversa"),
            "Heading" => s.t("Heading", "Encabezado"),
            _ => s.t("Q&A", "Pregunta y respuesta"),
        };
        let number = total - remaining.len() + 1;
        let source = path.clone();
        let label = s
            .vault
            .index
            .note(&path)
            .map_or(path.file_name(), |note| note.title.as_str());
        let content = col()
            .key("review-stage")
            .w_full()
            .py(24.0)
            .gap(16.0)
            .child(t.caption(format!("{} · {kind} · {number}/{total}", card.deck)))
            .child(
                row()
                    .key("study-source")
                    .role("link")
                    .label(label)
                    .w_full()
                    .min_h(48.0)
                    .center_y()
                    .hover_fill(t.selection)
                    .focus_ring(2.0, -2.0, t.accent)
                    .child(
                        text(label.to_owned())
                            .font(TextStyle::new(14.0, 600.0))
                            .color(t.accent)
                            .truncate(),
                    )
                    .on_press_tx(move |s: &mut WebAppState, tx| s.open(source.clone(), tx)),
            )
            .child(t.line())
            .child(t.caption(s.t("Question", "Pregunta")))
            .child(markdown(s, t, &path, &card.front_md, "study-front"));
        let content = if *revealed {
            content
                .child(t.line())
                .child(t.caption(s.t("Answer", "Respuesta")))
                .child(markdown(s, t, &path, &card.back_md, "study-back"))
        } else {
            content
        };
        pane = pane
            .child(scroll("study-body").child(content))
            .child(t.line());
        let busy = s.local_action == Some(Action::Review);
        let buttons = if *revealed {
            let rating_row = |start: usize, len: usize| {
                let labels = [
                    s.t("Again", "Otra vez"),
                    s.t("Hard", "Difícil"),
                    s.t("Good", "Bien"),
                    s.t("Easy", "Fácil"),
                ];
                let keys = ["rate-again", "rate-hard", "rate-good", "rate-easy"];
                (start..start + len).fold(row().w_full().gap(6.0), |out, i| {
                    let rating = Rating::from_level((i + 1) as u8).expect("four ratings");
                    let interval = localized_interval(s, &card.interval_previews[i]);
                    out.child(
                        col()
                            .key(keys[i])
                            .role("button")
                            .label(format!("{} · {interval}", labels[i]))
                            .w(0.0)
                            .grow(1.0)
                            .min_h(56.0)
                            .px(2.0)
                            .center()
                            .gap(3.0)
                            .border(1.0, t.line)
                            .radius(4.0)
                            .hover_fill(t.selection)
                            .focus_ring(2.0, -2.0, t.accent)
                            .disabled(busy)
                            .child(
                                text(labels[i])
                                    .font(TextStyle::new(13.0, 600.0))
                                    .color(t.ink)
                                    .truncate(),
                            )
                            .child(t.caption(interval))
                            .on_press_tx(move |s: &mut WebAppState, tx| s.rate(rating, tx)),
                    )
                })
            };
            if narrow {
                col()
                    .gap(6.0)
                    .child(rating_row(0, 2))
                    .child(rating_row(2, 2))
            } else {
                rating_row(0, 4)
            }
        } else {
            t.primary("reveal", s.t("Show answer", "Mostrar respuesta"))
                .w_full()
                .on_press(|s: &mut WebAppState| s.reveal())
        };
        return pane.child(
            col().w_full().pt(12.0).pb(4.0).child(buttons).child(
                t.item("skip", s.t("Skip", "Saltar"))
                    .w_full()
                    .disabled(busy)
                    .on_press_tx(|s: &mut WebAppState, tx| s.advance(false, tx)),
            ),
        );
    }

    let mut hub = col().w_full().py(28.0).gap(14.0);
    if let Study::Done(reviewed) = s.study {
        let count = if reviewed == 1 {
            s.t("card reviewed", "tarjeta repasada")
        } else {
            s.t("cards reviewed", "tarjetas repasadas")
        };
        hub = hub
            .child(t.title(s.t("Session complete", "Sesión terminada")))
            .child(t.caption(format!("{reviewed} {count}")))
            .child(
                t.primary("study-hub", s.t("Back to Study", "Volver a Estudio"))
                    .on_press(|s: &mut WebAppState| s.study = Study::Hub),
            );
        return pane.child(scroll("study-body").child(hub));
    }
    let data = &s.vault.overview;
    hub = hub
        .child(t.title(s.t("Study", "Estudio")))
        .child(t.caption(counts(s, data.due_today, data.new_today, data.total_cards)))
        .child(
            t.primary("start-review", s.t("Start review", "Comenzar repaso"))
                .w_full()
                .disabled(s.vault.queue.is_empty())
                .on_press_tx(|s: &mut WebAppState, tx| s.start_review(tx)),
        );
    if !data.decks.is_empty() {
        hub = hub.child(section(s.t("Decks", "Mazos"), t));
        for deck in &data.decks {
            hub = hub.child(summary_row(
                t,
                &deck.title,
                counts(s, deck.due, deck.new_count, deck.total),
            ));
        }
    }
    if !data.exams.is_empty() {
        hub = hub.child(section(s.t("Exams", "Exámenes"), t));
        for exam in &data.exams {
            let date = core_review::format_date(exam.target_date);
            let readiness = s.t("reviewed", "repasado");
            hub = hub.child(summary_row(
                t,
                &exam.name,
                format!("{date} · {}% {readiness}", exam.readiness_pct),
            ));
        }
    }
    pane.child(scroll("study-body").child(hub))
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

fn counts(s: &WebAppState, due: usize, new: usize, total: usize) -> String {
    let due_word = if due == 1 {
        s.t("due", "pendiente")
    } else {
        s.t("due", "pendientes")
    };
    let new_word = if new == 1 {
        s.t("new", "nueva")
    } else {
        s.t("new", "nuevas")
    };
    let total_word = if total == 1 {
        s.t("card", "tarjeta")
    } else {
        s.t("cards", "tarjetas")
    };
    format!("{due} {due_word} · {new} {new_word} · {total} {total_word}")
}

fn section(label: &str, t: Theme) -> El {
    text(label)
        .font(TextStyle::new(18.0, 600.0))
        .color(t.ink)
        .pt(12.0)
        .role("heading")
        .level(2)
}

fn summary_row(t: Theme, title: &str, detail: String) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(t.line())
        .child(
            text(title.to_owned())
                .font(TextStyle::new(15.0, 600.0))
                .color(t.ink)
                .w_full()
                .wrap(),
        )
        .child(t.caption(detail))
}
