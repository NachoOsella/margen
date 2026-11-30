//! Draggable dividers: the grip between a panel and the pane that it sizes.
//!
//! Each divider is a 6 px transparent grip centered on a 1 px rule, as Obsidian's are. The grip
//! carries the pointer and keyboard handlers; the rule brightens while the grip is hovered or
//! dragged.

use rune::{Cursor, Drag, El, Key, KeyEvent, Mods, Phase, Tx, el};

use crate::State;
use crate::theme::{self, Theme};

/// What one divider resizes and the range it allows.
pub struct Splitter {
    /// Element key; the drawn rule is keyed `{key}:line`.
    pub key: String,
    /// Accessible name, such as "Resize sidebar".
    pub label: String,
    /// The size the divider currently sets, in points.
    pub value: f32,
    pub min: f32,
    /// The lowest value a drag reports; below `min` lets the caller collapse the panel.
    pub floor: f32,
    pub max: f32,
    /// What a double press and Home return to.
    pub default: f32,
    /// How far one arrow key moves `value`.
    pub step: f32,
}

/// A vertical divider that applies `apply` on drag, arrow keys and double press.
///
/// The grip is a separator role: focusable, arrow keys resize by `step`, Home and End jump to
/// the bounds, and a double press restores `default`.
pub fn vertical(
    theme: &Theme,
    state: &State,
    splitter: Splitter,
    apply: impl Fn(&mut State, f32) + Clone + 'static,
) -> El {
    let Splitter {
        key,
        label,
        value,
        min,
        floor,
        max,
        default,
        step,
    } = splitter;
    let max = max.max(min);
    let floor = floor.min(min);
    let rule = el()
        .key(format!("{key}:line"))
        .w(theme::DIVIDER_WIDTH)
        .h_full()
        .fill(if state.splitter_hot(&key) {
            theme.accent
        } else {
            theme.border
        });
    let moving = apply.clone();
    let keys = apply.clone();
    let hover_key = key.clone();
    let down_key = key.clone();
    let up_key = key.clone();
    el().key(key.clone())
        .role("separator")
        .label(label)
        .focusable(true)
        .w(theme::DIVIDER_GRAB)
        .h_full()
        .center()
        .hit()
        .cursor(Cursor::ResizeColumn)
        .child(rule)
        .on_hover_change(move |state: &mut State, inside, _: &mut Tx| {
            state.set_splitter_hover(&hover_key, inside);
        })
        .on_drag(
            move |state: &mut State, drag: &mut Drag, tx: &mut Tx| match drag.phase {
                Phase::Down => {
                    // The press-time size, so every move applies the total travel from here.
                    drag.data = value;
                    state.set_splitter_drag(&down_key, true);
                }
                Phase::Move => {
                    moving(state, (drag.data + drag.dx).clamp(floor, max));
                    tx.instant();
                }
                Phase::Up => state.set_splitter_drag(&up_key, false),
            },
        )
        .on_key(move |state: &mut State, event: &KeyEvent, _: &mut Tx| {
            if event.mods != Mods::default() {
                return false;
            }
            let next = match event.key {
                Key::Left => value - step,
                Key::Right => value + step,
                Key::Home => min,
                Key::End => max,
                _ => return false,
            };
            keys(state, next.clamp(min, max));
            true
        })
        .on_double_press(move |state: &mut State| apply(state, default))
}
