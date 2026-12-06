//! Settings controls: the shared toggle, dropdown, slider and text field, the open row that
//! pairs a setting's name with one of them, and the hairline sections they sit in.
//!
//! A settings page is architectural, not boxed: an eyebrow names a group, its rows run edge to
//! edge between full-bleed hairlines, and only a live artifact (a palette preview, a type
//! specimen) gets an elevated surface.

use rune::{
    Align, Color, Drag, El, Phase, ScrollSpec, Shadow, Side, TextEdit, Tx, col, el, icon, row,
    spacer, text, text_input,
};

use crate::State;
use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::{self, Tier};

/// Handles a keystroke in a live field before its value is committed.
type InputChange = Box<dyn Fn(&mut State, &mut Tx)>;

pub fn field_height(theme: &Theme) -> f32 {
    theme::CONTROL_HEIGHT.max(theme.ui(400.0).line_height + 10.0)
}

/// Obsidian's switch: a 42 by 22 capsule, accent when on, with a crisp bright knob.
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
    let knob_fill = if theme.dark {
        theme::hex("#fbf1c7")
    } else {
        Color::WHITE
    };
    el().key(key)
        .role("switch")
        .label(label)
        .checked(on)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .size(theme::TOGGLE_WIDTH, theme::TOGGLE_HEIGHT)
        .radius(theme::TOGGLE_HEIGHT / 2.0)
        .border(1.0, if on { theme.accent } else { theme.border })
        .focus_border(theme.accent)
        .fill(if on { theme.accent } else { theme.border })
        .hover_fill(if on {
            theme.accent_hover
        } else {
            theme.border.mix(theme.text_faint, 0.22)
        })
        .press_fill(if on {
            theme.accent_press
        } else {
            theme.border.mix(theme.text_faint, 0.35)
        })
        .press_scale(0.96)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press(move |state: &mut State| flip(state))
        .child(
            el().size(theme::TOGGLE_KNOB, theme::TOGGLE_KNOB)
                .absolute(left, inset)
                .radius(theme::TOGGLE_KNOB / 2.0)
                .fill(knob_fill)
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: Color::BLACK.alpha(0.32),
                    inset: false,
                })
                .a11y_hidden(),
        )
}

/// The closed dropdown: Obsidian's crisp bordered button with current value and chevron.
pub fn dropdown_trigger(
    theme: &Theme,
    key: &str,
    label: &str,
    current: &str,
    expanded: bool,
) -> El {
    let fill = if theme.dark {
        theme::hex("#282828")
    } else {
        theme.input_bg
    };
    row()
        .key(key)
        .role("combobox")
        .label(label)
        .expanded(expanded)
        .controls(format!("{key}:menu"))
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .h(field_height(theme))
        .min_w(160.0)
        .px(11.0)
        .gap(10.0)
        .items_center()
        .justify_between()
        .radius(theme::CONTROL_RADIUS)
        .fill(fill)
        .hover_fill(theme.item_hover)
        .border(1.0, if expanded { theme.accent } else { theme.border })
        .hover_border(theme.accent.alpha(0.65))
        .focus_border(theme.accent)
        .child(
            text(current)
                .font(theme.ui(400.0))
                .color(theme.text_normal)
                .truncate(),
        )
        .child(icon(&icons::CHEVRON_DOWN, 14.0).color(theme.text_muted))
}

/// The list half of a font picker: a quiet chevron beside the family field.
pub fn dropdown_chevron(theme: &Theme, key: &str, label: &str, expanded: bool) -> El {
    el().key(key)
        .role("combobox")
        .label(label)
        .expanded(expanded)
        .controls(format!("{key}:menu"))
        .focusable(true)
        .press_on_return()
        .size(field_height(theme), field_height(theme))
        .center()
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.input_bg)
        .border(1.0, if expanded { theme.accent } else { theme.border })
        .hover_fill(theme.control_hover)
        .hover_border(theme.text_faint)
        .press_fill(theme.control_press)
        .press_scale(0.97)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .focus_border(theme.text_faint)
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
        .radius(8.0)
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
                .min_h(28.0)
                .px(10.0)
                .py(4.0)
                .gap(6.0)
                .items_center()
                .radius(theme::CONTROL_RADIUS)
                .fill(if *selected {
                    theme.item_active
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(theme.menu_hover())
                .focus_fill(theme.menu_hover())
                .no_focus_ring()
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
                        .min_w(0.0)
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
        if theme.dark {
            theme::hex("#fbf1c7")
        } else {
            Color::WHITE
        }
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
        .focus_border(theme.text_faint)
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
                        theme::hex("#282828")
                    } else {
                        theme.border
                    },
                )
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: Color::BLACK.alpha(0.35),
                    inset: false,
                })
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
        .min_w(54.0)
        .h(24.0)
        .px(8.0)
        .center()
        .radius(5.0)
        .fill(if theme.dark {
            theme::hex("#252626")
        } else {
            theme.tint
        })
        .border(1.0, theme.border)
        .a11y_hidden()
        .child(
            text(display)
                .font(theme.mono_at(11.5))
                .color(if enabled {
                    theme.text_muted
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
    build_text_field(
        theme,
        key,
        label,
        edit,
        placeholder,
        enabled,
        on_edit,
        None,
        on_commit,
    )
}

/// A text field that also reports every keystroke, for a control whose preview follows the
/// typing before the value is committed on Return or blur.
#[allow(clippy::too_many_arguments)]
pub fn live_text_field(
    theme: &Theme,
    key: &str,
    label: &str,
    edit: &TextEdit,
    placeholder: &str,
    enabled: bool,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
    on_change: impl Fn(&mut State, &mut Tx) + 'static,
    on_commit: impl Fn(&mut State) + 'static,
) -> El {
    build_text_field(
        theme,
        key,
        label,
        edit,
        placeholder,
        enabled,
        on_edit,
        Some(Box::new(on_change)),
        on_commit,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_text_field(
    theme: &Theme,
    key: &str,
    label: &str,
    edit: &TextEdit,
    placeholder: &str,
    enabled: bool,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
    on_change: Option<InputChange>,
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
        .min_w(120.0)
        .px(9.0)
        .py(5.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(if enabled {
            if theme.dark {
                theme::hex("#252626")
            } else {
                theme.input_bg
            }
        } else {
            theme.bg_primary
        })
        .border(1.0, theme.border)
        .focus_border(theme.accent)
        .hover_border(theme.accent.alpha(0.55))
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
    if let Some(on_change) = on_change {
        field = field.on_input_change(move |state: &mut State, tx: &mut Tx| on_change(state, tx));
    }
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

/// One setting: name and one-line description on the left, control on the right. Rows sit on
/// the page's two content edges, so every left label and every right control lines up.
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
                .font(theme.ui_at(12.0, 400.0).lh(16.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        );
    }
    row()
        .key(format!("settings:row:{key}"))
        .w_full()
        .min_h(46.0)
        .py(theme::SETTINGS_ROW_PAD)
        .gap(18.0)
        .items_center()
        .child(labels)
        .child(control)
}

/// A quiet group: an eyebrow over hairline-separated rows, on the page surface.
pub struct Section {
    head: El,
    body: El,
    rows: usize,
}

/// Starts an Obsidian-style settings section heading with a clean bottom rule.
pub fn section(theme: &Theme, title: &str) -> Section {
    let head = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .pb(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            text(title.to_owned())
                .font(theme.ui_at(14.5, 600.0).lh(20.0))
                .color(theme.md.headings[1]),
        );
    Section {
        head,
        body: col().w_full().min_w(0.0),
        rows: 0,
    }
}

impl Section {
    /// Puts a control on the eyebrow line, level with the title.
    pub fn action(mut self, control: El) -> Self {
        self.head = self.head.child(spacer()).child(control);
        self
    }

    /// Adds a full-width row, with a hairline above every row after the first.
    pub fn row(mut self, theme: &Theme, row: El) -> Self {
        if self.rows > 0 {
            self.body = self.body.child(divider(theme));
        }
        self.body = self.body.child(row);
        self.rows += 1;
        self
    }

    /// Adds content that is not a row: a tile grid, a specimen, a form.
    pub fn block(mut self, el: El) -> Self {
        self.body = self.body.child(el);
        self
    }

    pub fn build(self) -> El {
        col().w_full().min_w(0.0).child(self.head).child(self.body)
    }
}

/// The full-bleed hairline between two rows.
pub fn divider(theme: &Theme) -> El {
    el().w_full().h(1.0).fill(theme.border).a11y_hidden()
}

/// An elevated surface, kept for a live artifact such as a palette preview or a type specimen.
pub fn surface(theme: &Theme) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .radius(10.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.border)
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

/// A recessed segmented control in Obsidian Material Gruvbox style: deep track with a crisp
/// accent-tinted active pill.
pub fn segments<const N: usize>(
    theme: &Theme,
    label: &str,
    items: [(&'static str, &'static str); N],
    selected: Option<usize>,
    pick: impl Fn(&mut State, usize) + Copy + 'static,
) -> El {
    let track_fill = if theme.dark {
        theme::hex("#181a1b")
    } else {
        theme.track
    };
    let mut control = row()
        .role("radiogroup")
        .label(label)
        .items_center()
        .padding(3.0)
        .gap(2.0)
        .radius(7.0)
        .fill(track_fill)
        .border(1.0, theme.border);
    for (index, (key, name)) in items.into_iter().enumerate() {
        let active = selected == Some(index);
        let pill = row()
            .key(key)
            .role("radio")
            .label(name)
            .checked(active)
            .focusable(true)
            .press_on_return()
            .cursor(rune::Cursor::Pointer)
            .min_h(24.0)
            .px(10.0)
            .items_center()
            .radius(5.0)
            .fill(if active {
                theme.accent_soft
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    theme.accent.alpha(0.50)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(if active {
                theme.accent_soft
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
                    .font(theme.ui(if active { 600.0 } else { 400.0 }))
                    .color(if active {
                        theme.accent
                    } else {
                        theme.text_muted
                    })
                    .nowrap(),
            );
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
