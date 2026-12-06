//! The shared table chrome: outer frame, interior rules and cell padding.
//!
//! Every Markdown table in the reading view goes through this renderer, so borders, alignment
//! and padding stay consistent across notes.

use rune::{El, col, el, row};

use crate::theme::Theme;

pub fn view(
    theme: &Theme,
    key: impl Into<String>,
    headers: Vec<El>,
    rows: Vec<Vec<El>>,
    weights: &[f32],
    row_keys: &[String],
    narrow: bool,
) -> El {
    // A narrow pane gives its columns the room the padding would take.
    let pad_x = if narrow { 8.0 } else { 12.0 };
    let columns = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    let shares = shares(columns, weights);

    let radius = theme.table_radius;
    let mut table = col()
        .key(key)
        .w_full()
        .border(1.0, theme.border)
        .radius(radius)
        .clip_rounded(radius)
        .fill(theme.bg_primary);

    let mut head = row()
        .w_full()
        .fill(theme.table_head_bg)
        .border_sides([0.0, 0.0, 2.0, 0.0], theme.border);
    for (i, cell) in headers.into_iter().enumerate() {
        head = head.child(cell_at(
            theme,
            shares[i],
            pad_x,
            i + 1 != columns,
            false,
            cell,
        ));
    }
    table = table.child(head);

    let row_count = rows.len();
    for (r, cells) in rows.into_iter().enumerate() {
        let last = r + 1 == row_count;
        let row_bg = if r % 2 == 0 {
            theme.table_odd_bg
        } else {
            theme.table_even_bg
        };
        let mut line = row().w_full().fill(row_bg).hover_fill(theme.table_hover_bg);
        if let Some(row_key) = row_keys.get(r) {
            line = line.key(row_key.clone());
        }
        for (i, cell) in cells.into_iter().enumerate() {
            line = line.child(cell_at(
                theme,
                shares[i],
                pad_x,
                i + 1 != columns,
                !last,
                cell,
            ));
        }
        table = table.child(line);
    }
    table
}

fn shares(columns: usize, weights: &[f32]) -> Vec<f32> {
    if columns == 0 {
        return Vec::new();
    }
    let mut weights = if weights.len() == columns {
        weights.to_vec()
    } else {
        vec![1.0; columns]
    };
    for weight in &mut weights {
        if !weight.is_finite() || *weight <= 0.0 {
            *weight = 1.0;
        }
    }
    let total: f32 = weights.iter().sum();
    weights.into_iter().map(|weight| weight / total).collect()
}

fn cell_at(theme: &Theme, share: f32, pad_x: f32, right: bool, bottom: bool, child: El) -> El {
    el().w_frac(share)
        .min_w(0.0)
        .px(pad_x)
        .py(8.0)
        .border_sides(
            [
                0.0,
                if right { 1.0 } else { 0.0 },
                if bottom { 1.0 } else { 0.0 },
                0.0,
            ],
            theme.border.alpha(0.8),
        )
        .child(child)
}
