//! Settings controls: Obsidian's toggle, dropdown, slider and text field, and the row that pairs
//! a setting's name and description with one of them.

use rune::{
    Align, Color, Drag, El, Phase, ScrollSpec, Shadow, Side, TextEdit, Tx, col, el, icon, row,
    text, text_input,
};

use crate::State;
use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::{self, Tier};

fn field_height(theme: &Theme) -> f32 {
    theme::CONTROL_HEIGHT.max(theme.ui(400.0).line_height + 10.0)
}

/// Obsidian's switch: a 36 by 20 pill, accent when on, with the knob sliding to the other end.
pub fn toggle(
    theme: &Theme,
    key: &str,
    label: &str,
    on: bool,
    flip: impl Fn(&mut State) + 'static,
) -> El {
    let inset = (theme::TOGGLE_HEIGHT - theme::TOGGLE_KNOB) / 2.0;
    let left = if on {
        theme::TOGGLE_WIDTH - theme::TOGGLE_KNOB - inset
    } else {
        inset
    };
    el().key(key)
        .role("switch")
        .label(label)
        .checked(on)
        .focusable(true)
        .size(theme::TOGGLE_WIDTH, theme::TOGGLE_HEIGHT)
        .radius(theme::TOGGLE_HEIGHT / 2.0)
        .border(1.0, if on { theme.accent } else { theme.modal_border })
        .focus_border(theme.accent)
        .fill(if on { theme.accent } else { theme.border })
        .hover_fill(if on {
            theme.accent_hover
        } else {
            theme.border.mix(theme.text_faint, 0.25)
        })
        .press_fill(if on {
            theme.accent_press
        } else {
            theme.border.mix(theme.text_faint, 0.40)
        })
        .press_scale(0.96)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press(move |state: &mut State| flip(state))
        .child(
            el().size(theme::TOGGLE_KNOB, theme::TOGGLE_KNOB)
                .absolute(left, inset)
                .radius(theme::TOGGLE_KNOB / 2.0)
                .fill(if on {
                    theme.on_accent
                } else {
                    theme.text_muted
                })
                .a11y_hidden(),
        )
}

/// The closed dropdown: the current value and a chevron. Its menu shares the trigger's key plus
/// `:menu`, which the trigger points at with `aria-controls`.
pub fn dropdown_trigger(
    theme: &Theme,
    key: &str,
    label: &str,
    current: &str,
    expanded: bool,
) -> El {
    row()
        .key(key)
        .role("combobox")
        .label(label)
        .expanded(expanded)
        .controls(format!("{key}:menu"))
        .focusable(true)
        .h(field_height(theme))
        .min_w(150.0)
        .px(10.0)
        .gap(10.0)
        .items_center()
        .justify_between()
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.input_bg)
        .border(1.0, if expanded { theme.accent } else { theme.border })
        .hover_border(theme.text_faint)
        .focus_border(theme.accent)
        .child(
            text(current)
                .font(theme.ui(400.0))
                .color(theme.text_normal)
                .truncate(),
        )
        .child(icon(&icons::CHEVRON_DOWN, 14.0).color(theme.text_faint))
}

/// The open dropdown, anchored under its trigger. A press outside or Escape closes it.
pub fn dropdown_menu(
    theme: &Theme,
    trigger: &str,
    label: &str,
    options: &[(String, bool)],
    pick: impl Fn(&mut State, &mut Tx, usize) + 'static,
) -> El {
    let trigger_role = trigger.to_owned();
    let return_key = trigger_role.clone();
    let option_key = |index: usize| format!("{trigger}:option:{index}");
    let count = options.len();
    let navigation_trigger = trigger_role.clone();
    let mut menu = col()
        .key(format!("{trigger}:menu"))
        .role("listbox")
        .label(label)
        .anchored_fit(trigger, Side::Bottom, Align::Start, 4.0)
        .min_w(180.0)
        // Ten 28-point rows plus the list's own padding: a scrolling menu never cuts a row.
        .max_h(288.0)
        .scroll(ScrollSpec::default())
        .py(4.0)
        .radius(7.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.menu_shadow())
        .modal_tx(true, move |state: &mut State, tx: &mut Tx| {
            state.settings.open_menu = None;
            tx.focus(return_key.clone(), true);
        })
        .on_key(
            move |_state: &mut State, event: &rune::KeyEvent, tx: &mut Tx| {
                let step: isize = match event.key {
                    rune::Key::Down => 1,
                    rune::Key::Up => -1,
                    _ => return false,
                };
                if event.mods != rune::Mods::default() || count == 0 {
                    return false;
                }
                let current = tx
                    .focused()
                    .and_then(|key| {
                        key.rsplit_once(":option:")
                            .map(|(_, index)| index.to_owned())
                    })
                    .and_then(|index| index.parse::<usize>().ok())
                    .unwrap_or(0);
                let next = (current as isize + step).rem_euclid(count as isize) as usize;
                tx.focus(format!("{navigation_trigger}:option:{next}"), true);
                true
            },
        );
    let pick = std::rc::Rc::new(pick);
    for (index, (name, selected)) in options.iter().enumerate() {
        let item_label = name.clone();
        let pick = std::rc::Rc::clone(&pick);
        menu = menu.child(
            row()
                .key(option_key(index))
                .role("option")
                .label(name)
                .checked(*selected)
                .focusable(true)
                .press_on_return()
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .items_center()
                .radius(theme::CONTROL_RADIUS)
                .fill(if *selected {
                    theme.item_active
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(theme.item_hover)
                .press_fill(theme.item_active)
                .press_scale(0.99)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.settings.open_menu = None;
                    pick(state, tx, index);
                })
                .child(
                    text(item_label)
                        .font(theme.ui(400.0))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .truncate(),
                )
                .child(if *selected {
                    icon(&icons::CHECK, 14.0).color(theme.accent)
                } else {
                    el().size(14.0, 14.0)
                }),
        );
    }
    menu
}

/// Obsidian's numeric slider: a 4-point track with the accent fill and a small knob, plus the
/// value to its right. Dragging previews the value in the frame and commits on release, so one
/// gesture writes the file once.
pub struct Slider<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub display: String,
    pub enabled: bool,
}

pub fn slider(
    theme: &Theme,
    spec: Slider<'_>,
    preview: impl Fn(&mut State, f32) + 'static,
    commit: impl Fn(&mut State, f32) + 'static,
) -> El {
    let Slider {
        key,
        label,
        value,
        min,
        max,
        step,
        display,
        enabled,
    } = spec;
    let span = (max - min).max(f32::EPSILON);
    let frac = ((value - min) / span).clamp(0.0, 1.0);
    let travel = theme::SLIDER_WIDTH - theme::SLIDER_KNOB;

    let quantize = move |raw: f32| {
        let steps = ((raw.clamp(min, max) - min) / step).round();
        (min + steps * step).clamp(min, max)
    };
    let track_color = if enabled {
        theme.border
    } else {
        theme.border.alpha(0.5)
    };
    let fill_color = if enabled {
        theme.accent
    } else {
        theme.text_faint
    };
    let knob_color = if enabled {
        Color::WHITE
    } else {
        theme.text_muted
    };

    let preview = std::rc::Rc::new(preview);
    let commit = std::rc::Rc::new(commit);

    let mut control = el()
        .key(key)
        .role("slider")
        .label(label)
        .a11y_value(display.clone())
        .range_value(f64::from(value), f64::from(min), f64::from(max))
        .range_step(f64::from(step))
        .size(theme::SLIDER_WIDTH, theme::SLIDER_HIT_HEIGHT)
        .radius(6.0)
        .focus_border(theme.accent)
        .child(
            el().size(theme::SLIDER_WIDTH, theme::SLIDER_BAR)
                .absolute(0.0, (theme::SLIDER_HIT_HEIGHT - theme::SLIDER_BAR) / 2.0)
                .radius(theme::SLIDER_BAR / 2.0)
                .fill(track_color)
                .a11y_hidden(),
        )
        .child(
            el().size(
                (theme::SLIDER_KNOB / 2.0 + frac * travel).min(theme::SLIDER_WIDTH),
                theme::SLIDER_BAR,
            )
            .absolute(0.0, (theme::SLIDER_HIT_HEIGHT - theme::SLIDER_BAR) / 2.0)
            .radius(theme::SLIDER_BAR / 2.0)
            .fill(fill_color)
            .a11y_hidden(),
        )
        .child(
            el().size(theme::SLIDER_KNOB, theme::SLIDER_KNOB)
                .absolute(
                    frac * travel,
                    (theme::SLIDER_HIT_HEIGHT - theme::SLIDER_KNOB) / 2.0,
                )
                .radius(theme::SLIDER_KNOB / 2.0)
                .fill(knob_color)
                .border(
                    1.0,
                    if theme.dark {
                        Color::BLACK.alpha(0.35)
                    } else {
                        theme.border
                    },
                )
                .a11y_hidden(),
        );

    if enabled {
        let preview_step = std::rc::Rc::clone(&preview);
        let preview_limit = std::rc::Rc::clone(&preview);
        let preview_set = std::rc::Rc::clone(&preview);
        let preview_drag = preview;
        let commit_step = std::rc::Rc::clone(&commit);
        let commit_limit = std::rc::Rc::clone(&commit);
        let commit_set = std::rc::Rc::clone(&commit);
        let commit_drag = commit;
        control = control
            .focusable(true)
            .on_step(move |state: &mut State, delta: i32, _: &mut Tx| {
                let next = quantize(value + delta as f32 * step);
                preview_step(state, next);
                commit_step(state, next);
            })
            .on_step_limit(move |state: &mut State, to_max: bool, _: &mut Tx| {
                let next = if to_max { max } else { min };
                preview_limit(state, next);
                commit_limit(state, next);
            })
            .on_set_value(move |state: &mut State, target: f64, _: &mut Tx| {
                let next = quantize(target as f32);
                preview_set(state, next);
                commit_set(state, next);
            })
            .on_drag(move |state: &mut State, drag: &mut Drag, _: &mut Tx| {
                let raw = min + (drag.x / drag.w.max(f32::EPSILON)) * span;
                let next = quantize(raw);
                match drag.phase {
                    Phase::Down | Phase::Move => preview_drag(state, next),
                    Phase::Up => commit_drag(state, next),
                }
            });
    } else {
        control = control.disabled(true);
    }

    let value_text = row()
        .w(64.0)
        .h(24.0)
        .center()
        .radius(5.0)
        .fill(theme.tint)
        .border(1.0, theme.border)
        .a11y_hidden()
        .child(
            text(display)
                .font(theme.mono_at(11.0))
                .color(if enabled {
                    theme.text_normal
                } else {
                    theme.text_faint
                })
                .nowrap(),
        );

    row()
        .key(format!("{key}:control"))
        .gap(10.0)
        .items_center()
        .child(control)
        .child(value_text)
}

/// A text field in Obsidian's form style: a 30-point box with the vault's form background.
#[allow(clippy::too_many_arguments)]
pub fn text_field(
    theme: &Theme,
    key: &str,
    label: &str,
    edit: &TextEdit,
    placeholder: &str,
    enabled: bool,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
    on_commit: impl Fn(&mut State) + 'static,
) -> El {
    let on_commit = std::rc::Rc::new(on_commit);
    let commit_blur = std::rc::Rc::clone(&on_commit);
    let commit_submit = on_commit;
    let mut field = text_input(edit, theme.ui(400.0))
        .key(key)
        .label(label)
        .single_line()
        .h(field_height(theme))
        .min_w(200.0)
        .px(9.0)
        .py(5.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(if enabled {
            theme.input_bg
        } else {
            theme.bg_primary
        })
        .border(1.0, theme.border)
        .focus_border(theme.accent)
        .hover_border(theme.modal_border)
        .color(if enabled {
            theme.text_normal
        } else {
            theme.text_faint
        })
        .placeholder(
            placeholder,
            if enabled {
                theme.text_muted
            } else {
                theme.text_faint
            },
        )
        .on_edit(on_edit);
    if enabled {
        field = field
            .on_submit(move |state: &mut State, _: &mut Tx| commit_submit(state))
            .on_focus_change(move |state: &mut State, focused: bool, _: &mut Tx| {
                if !focused {
                    commit_blur(state);
                }
            });
    } else {
        field = field.read_only(true).disabled(true);
    }
    field
}

/// One setting: name and description on the left, control on the right.
pub fn setting_row(theme: &Theme, key: &str, name: &str, description: &str, control: El) -> El {
    let mut labels = col().grow(1.0).min_w(0.0).gap(2.0).items_start().child(
        text(name)
            .font(theme.ui(500.0))
            .color(theme.text_normal)
            .w_full()
            .wrap(),
    );
    if !description.is_empty() {
        labels = labels.child(
            text(description)
                .font(theme.ui_at(12.0, 400.0).lh(17.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        );
    }
    row()
        .key(format!("settings:row:{key}"))
        .w_full()
        .px(14.0)
        .py(theme::SETTINGS_ROW_PAD)
        .gap(14.0)
        .items_center()
        .child(labels)
        .child(control)
}

pub fn card(theme: &Theme) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .radius(9.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.border)
}

pub fn heading(theme: &Theme, label: &str) -> El {
    text(label.to_owned())
        .font(theme.ui_at(13.0, 600.0).lh(18.0))
        .color(theme.text_normal)
        .wrap()
}

/// A settings button: solid accent when `accent`, a restrained raised surface otherwise. Both
/// use the shared tier system, so a primary action keeps its accent under the pointer.
pub fn button(theme: &Theme, key: &str, label: &str, accent: bool) -> El {
    widgets::button(
        theme,
        key,
        label,
        if accent {
            Tier::Primary
        } else {
            Tier::Secondary
        },
    )
}

/// A destructive settings action, such as confirming a theme deletion.
pub fn danger_button(theme: &Theme, key: &str, label: &str) -> El {
    widgets::button(theme, key, label, Tier::Danger)
}

/// A recessed segmented control: one inset track, one elevated pill for the active segment.
/// Hovering the active pill never greys it out; the inactive segments get a quiet pill of
/// their own.
pub fn segments<const N: usize>(
    theme: &Theme,
    label: &str,
    items: [(&'static str, &'static str); N],
    selected: Option<usize>,
    pick: impl Fn(&mut State, usize) + Copy + 'static,
) -> El {
    let mut control = row()
        .role("radiogroup")
        .label(label)
        .items_center()
        .padding(3.0)
        .gap(2.0)
        .radius(8.0)
        .fill(theme.track);
    for (index, (key, name)) in items.into_iter().enumerate() {
        let active = selected == Some(index);
        let mut pill = row()
            .key(key)
            .role("radio")
            .label(name)
            .checked(active)
            .focusable(true)
            .press_on_return()
            .min_h(24.0)
            .px(10.0)
            .items_center()
            .radius(5.0)
            .fill(if active {
                theme.raised
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    theme.border
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(if active {
                theme.raised
            } else {
                theme.item_hover
            })
            .press_scale(0.97)
            .focus_border(theme.accent)
            .on_press(move |state: &mut State| pick(state, index))
            .on_key(
                move |state: &mut State, event: &rune::KeyEvent, tx: &mut Tx| {
                    if event.mods != rune::Mods::default() {
                        return false;
                    }
                    let delta = match event.key {
                        rune::Key::Left => -1,
                        rune::Key::Right => 1,
                        _ => return false,
                    };
                    let next = (index as isize + delta).rem_euclid(N as isize) as usize;
                    pick(state, next);
                    tx.focus(items[next].0, true);
                    true
                },
            )
            .child(
                text(name)
                    .font(theme.ui(if active { 500.0 } else { 400.0 }))
                    .color(if active {
                        theme.text_normal
                    } else {
                        theme.text_muted
                    })
                    .nowrap(),
            );
        if active {
            pill = pill.box_shadow(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: theme.shadow.alpha(if theme.dark { 0.35 } else { 0.25 }),
                inset: false,
            });
        }
        control = control.child(pill);
    }
    control
}

/// A read-only value shown where a control would be: the vault folder and the settings file.
pub fn static_value(theme: &Theme, text_value: &str) -> El {
    text(text_value.to_owned())
        .font(theme.ui(400.0))
        .color(theme.text_muted)
        .max_w(320.0)
        .truncate()
        .help(text_value)
}
