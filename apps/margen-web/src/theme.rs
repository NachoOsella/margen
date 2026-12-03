//! Margen Web's design system: one warm palette per appearance, type scale, radii and the
//! tactile control builders every view shares.
//!
//! Interactive elements show hover and press with fills and never draw a coloured focus ring;
//! keyboard focus reuses the neutral hover fill.
//!
//! Those fills land on the frame the pointer acts on instead of easing in and out. Rune keeps a
//! touch's last position as hover once the finger lifts, so springs on the hover track drew about
//! half a second of frames nobody saw after every tap on a shared control, and the next tap waited
//! behind them. The pressed scale keeps its instant drop and pop, which costs one frame either way.

use rune::{
    Anim, Color, Cursor, El, HelpLook, Icon, ScrollSpec, Shadow, TextStyle, col, el, icon, row,
    text,
};

use crate::WebAppState;

/// Corner radii.
pub(crate) const RADIUS_SM: f32 = 8.0;
pub(crate) const RADIUS: f32 = 10.0;
pub(crate) const RADIUS_LG: f32 = 14.0;
/// Width of the reading column.
pub(crate) const READ_WIDTH: f32 = 740.0;
/// The narrow layout ends here.
pub(crate) const BREAKPOINT: f32 = 720.0;
/// Tabular figures for counts, intervals and dates.
pub(crate) const TNUM: &str = "'tnum' 1";

/// A semantic surface, border and ink set, as used by sync states and review ratings.
#[derive(Clone, Copy)]
pub(crate) struct Tone {
    pub surface: Color,
    pub border: Color,
    pub ink: Color,
}

#[derive(Clone, Copy)]
pub(crate) struct Theme {
    pub light: bool,
    pub bg: Color,
    pub sidebar: Color,
    pub surface: Color,
    pub elevated: Color,
    pub input: Color,
    pub line: Color,
    pub line_strong: Color,
    pub ink: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_press: Color,
    pub on_accent: Color,
    pub accent_soft: Color,
    pub hover: Color,
    pub press: Color,
    pub code_bg: Color,
    pub code_head: Color,
    pub quote: Color,
    pub scrim: Color,
    pub shadow: Color,
    pub green: Color,
    pub amber: Color,
    pub coral: Color,
    pub blue: Color,
    pub again: Tone,
    pub hard: Tone,
    pub good: Tone,
    pub easy: Tone,
    pub danger: Tone,
}

fn c(value: &str) -> Color {
    rune::color::hex(value).expect("valid palette color")
}

/// A tinted surface for `hue`: a faint wash, a crisp border and readable ink.
fn tone(hue: Color, ink: Color, wash: f32, edge: f32) -> Tone {
    Tone {
        surface: hue.alpha(wash),
        border: hue.alpha(edge),
        ink,
    }
}

impl Theme {
    pub fn new(light: bool) -> Self {
        let (coral, amber, green, teal) = (c("#E06C75"), c("#D99B4E"), c("#4FA87B"), c("#4E9BB5"));
        if light {
            let accent = c("#B55E22");
            Self {
                light,
                bg: c("#FBF9F5"),
                sidebar: c("#F3EFE8"),
                surface: c("#FFFFFF"),
                elevated: c("#FFFDF9"),
                input: c("#F4F0E9"),
                line: c("#E4DDD2"),
                line_strong: c("#CFC6B8"),
                ink: c("#1F1C18"),
                muted: c("#6E665C"),
                faint: c("#9A9185"),
                accent,
                accent_hover: c("#A3531C"),
                accent_press: c("#8E4816"),
                on_accent: c("#FFFFFF"),
                accent_soft: accent.alpha(0.10),
                hover: c("#EFEAE2"),
                press: c("#E6DFD4"),
                code_bg: c("#F5F1EA"),
                code_head: c("#EEE8DF"),
                quote: c("#F6EEE6"),
                scrim: c("#1F1C18").alpha(0.28),
                shadow: c("#3A2A1A").alpha(0.12),
                green: c("#2F7D55"),
                amber: c("#9A5B14"),
                coral: c("#B8323E"),
                blue: c("#2F6C86"),
                again: tone(coral, c("#A42A36"), 0.09, 0.42),
                hard: tone(amber, c("#8A5110"), 0.11, 0.48),
                good: tone(green, c("#1F6B43"), 0.10, 0.45),
                easy: tone(teal, c("#1D5F78"), 0.10, 0.45),
                danger: tone(coral, c("#A42A36"), 0.08, 0.35),
            }
        } else {
            let accent = c("#D98A4E");
            Self {
                light,
                bg: c("#141210"),
                sidebar: c("#181613"),
                surface: c("#1D1A17"),
                elevated: c("#24201C"),
                input: c("#191714"),
                line: c("#2B2622"),
                line_strong: c("#3A342E"),
                ink: c("#ECE7DF"),
                muted: c("#9D958B"),
                faint: c("#6A635B"),
                accent,
                accent_hover: c("#E39A62"),
                accent_press: c("#C77B42"),
                on_accent: c("#1A120B"),
                accent_soft: accent.alpha(0.14),
                hover: c("#221F1B"),
                press: c("#2A2621"),
                code_bg: c("#1A1815"),
                code_head: c("#201D19"),
                quote: c("#1E1A16"),
                scrim: c("#000000").alpha(0.5),
                shadow: c("#000000").alpha(0.42),
                green: c("#7FC79C"),
                amber: c("#E0AE6A"),
                coral: c("#EC8F96"),
                blue: c("#86BFD3"),
                again: tone(coral, c("#F2A3A9"), 0.12, 0.45),
                hard: tone(amber, c("#EDC48D"), 0.12, 0.45),
                good: tone(green, c("#93D6AE"), 0.12, 0.45),
                easy: tone(teal, c("#9BCFE0"), 0.12, 0.45),
                danger: tone(coral, c("#F2A3A9"), 0.10, 0.38),
            }
        }
    }

    pub fn elevation(self, y: f32, blur: f32) -> Shadow {
        Shadow {
            x: 0.0,
            y,
            blur,
            spread: 0.0,
            color: self.shadow,
            inset: false,
        }
    }

    /// Tooltips on the palette's elevated surface with a hairline edge and a soft shadow.
    /// Keyboard focus never opens one, so tabbing stays quiet.
    pub fn help_look(self) -> HelpLook {
        HelpLook::system(!self.light)
            .fill(self.elevated)
            .ink(self.ink)
            .ring(1.0, self.line_strong)
            .radius(RADIUS_SM - 1.0)
            .padding(9.0, 6.0)
            .font(TextStyle::new(12.5, 500.0).lh(16.0))
            .max_width(Some(280.0))
            .gap(6.0)
            .margin(8.0)
            .delay(0.45)
            .skip_delay(0.3)
            .on_focus(false)
            .fade(0.08, 0.06, 0.97)
            .shadows([self.elevation(4.0, 14.0)])
            .keycaps(
                self.hover,
                self.muted,
                TextStyle::new(11.0, 600.0).lh(11.0).features(TNUM),
                false,
            )
            .keycap_shape(18.0, 5.0, 5.0, 3.0, 8.0)
            .keycap_icon(rune::HelpKey::modifier_icon)
    }

    pub fn line(self) -> El {
        el().w_full().h(1.0).fill(self.line)
    }

    pub fn vline(self) -> El {
        el().w(1.0).h_full().fill(self.line)
    }

    pub fn title(self, label: impl Into<String>) -> El {
        text(label.into())
            .font(TextStyle::new(26.0, 700.0).tracking(-0.4))
            .color(self.ink)
            .wrap()
            .w_full()
            .role("heading")
            .level(1)
    }

    pub fn caption(self, label: impl Into<String>) -> El {
        text(label.into())
            .font(TextStyle::new(13.0, 400.0))
            .color(self.muted)
            .wrap()
    }

    /// A small section label above a group of rows.
    pub fn eyebrow(self, label: impl Into<String>) -> El {
        text(label.into())
            .font(TextStyle::new(12.0, 600.0).tracking(0.3))
            .color(self.faint)
            .role("heading")
            .level(2)
    }

    /// Hover, press and keyboard focus shown as neutral fills, with a pointer cursor.
    pub fn tactile(self, e: El) -> El {
        e.cursor(Cursor::Pointer)
            .hover_fill(self.hover)
            .press_fill(self.press)
            .focus_fill(self.hover)
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .press_motion(Anim::INSTANT, Anim::INSTANT)
            .no_focus_ring()
    }

    /// Dims a control that cannot act right now.
    pub fn enabled(self, e: El, enabled: bool) -> El {
        if enabled {
            e
        } else {
            e.disabled(true).opacity(0.42)
        }
    }

    pub fn icon_button(self, key: &str, glyph: &'static Icon, label: &str) -> El {
        self.tactile(
            el().key(key)
                .role("button")
                .label(label)
                .help(label)
                .size(44.0, 44.0)
                .center()
                .radius(RADIUS)
                .press_scale(0.94)
                .hover_group_pointer()
                .child(icon(glyph, 20.0).color(self.muted).group_color(self.ink)),
        )
    }

    /// A quiet text button, optionally with a leading icon.
    pub fn button(self, key: &str, glyph: Option<&'static Icon>, label: &str) -> El {
        let mut out = row()
            .key(key)
            .role("button")
            .label(label)
            .h(40.0)
            .px(14.0)
            .gap(8.0)
            .center()
            .radius(RADIUS)
            .fill(self.surface)
            .border(1.0, self.line)
            .press_scale(0.98);
        if let Some(glyph) = glyph {
            out = out.child(icon(glyph, 16.0).color(self.muted));
        }
        self.tactile(
            out.child(
                text(label)
                    .font(TextStyle::new(14.0, 600.0))
                    .color(self.ink)
                    .truncate(),
            ),
        )
    }

    /// A borderless text button for secondary actions such as Cancel or Skip.
    pub fn ghost(self, key: &str, glyph: Option<&'static Icon>, label: &str) -> El {
        let mut out = row()
            .key(key)
            .role("button")
            .label(label)
            .h(40.0)
            .px(12.0)
            .gap(7.0)
            .center()
            .radius(RADIUS)
            .press_scale(0.97)
            .hover_group_pointer();
        if let Some(glyph) = glyph {
            out = out.child(icon(glyph, 16.0).color(self.muted).group_color(self.ink));
        }
        self.tactile(
            out.child(
                text(label)
                    .font(TextStyle::new(14.0, 600.0))
                    .color(self.muted)
                    .group_color(self.ink)
                    .truncate(),
            ),
        )
    }

    pub fn primary(self, key: &str, glyph: Option<&'static Icon>, label: &str) -> El {
        let mut out = row()
            .key(key)
            .role("button")
            .label(label)
            .h(48.0)
            .px(18.0)
            .gap(9.0)
            .center()
            .radius(RADIUS + 2.0)
            .fill(self.accent)
            .hover_fill(self.accent_hover)
            .press_fill(self.accent_press)
            .focus_fill(self.accent_hover)
            .press_scale(0.98)
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .press_motion(Anim::INSTANT, Anim::INSTANT)
            .cursor(Cursor::Pointer)
            .no_focus_ring();
        if let Some(glyph) = glyph {
            out = out.child(icon(glyph, 17.0).color(self.on_accent));
        }
        out.child(
            text(label)
                .font(TextStyle::new(15.0, 650.0))
                .color(self.on_accent)
                .truncate(),
        )
    }

    /// The track of a segmented control.
    pub fn segmented(self) -> El {
        row()
            .w_full()
            .padding(3.0)
            .gap(3.0)
            .radius(RADIUS)
            .fill(self.input)
            .border(1.0, self.line)
            .role("radiogroup")
    }

    /// One option of a segmented control; the caller attaches its press handler.
    pub fn segment(self, key: &str, glyph: Option<&'static Icon>, label: &str, active: bool) -> El {
        let ink = if active { self.ink } else { self.muted };
        let mut out = row()
            .key(key)
            .role("radio")
            .label(label)
            .checked(active)
            .w(0.0)
            .grow(1.0)
            .h(34.0)
            .gap(7.0)
            .center()
            .radius(RADIUS - 3.0)
            .cursor(Cursor::Pointer)
            .no_focus_ring()
            .press_scale(0.98)
            .hover_motion(Anim::INSTANT, Anim::INSTANT)
            .press_motion(Anim::INSTANT, Anim::INSTANT);
        out = if active {
            out.fill(self.elevated)
                .border(1.0, self.line)
                .box_shadow(self.elevation(1.0, 3.0))
        } else {
            out.hover_fill(self.hover).focus_fill(self.hover)
        };
        if let Some(glyph) = glyph {
            out = out.child(icon(glyph, 15.0).color(ink));
        }
        out.child(
            text(label)
                .font(TextStyle::new(13.0, if active { 600.0 } else { 500.0 }))
                .color(ink)
                .truncate(),
        )
    }

    /// A bordered field frame holding a single-line text input, with an optional leading icon.
    pub fn field_frame(self, glyph: Option<&'static Icon>, input: El, height: f32) -> El {
        let mut frame = row()
            .w_full()
            .h(height)
            .pl(if glyph.is_some() { 12.0 } else { 2.0 })
            .pr(4.0)
            .gap(2.0)
            .center_y()
            .radius(RADIUS)
            .fill(self.input)
            .border(1.0, self.line)
            .hover_border(self.line_strong)
            .focus_within_ring(1.0, -1.0, self.line_strong);
        if let Some(glyph) = glyph {
            frame = frame.child(icon(glyph, 17.0).color(self.faint));
        }
        frame.child(input.w(0.0).grow(1.0))
    }

    /// A slim horizontal bar filled to `fraction`.
    pub fn progress(self, fraction: f32, height: f32, color: Color) -> El {
        let fraction = fraction.clamp(0.0, 1.0);
        let mut track = row()
            .w_full()
            .h(height)
            .radius(height / 2.0)
            .fill(self.line);
        if fraction > 0.0 {
            track = track.child(
                el().w_frac(fraction)
                    .h_full()
                    .radius(height / 2.0)
                    .fill(color),
            );
        }
        track
    }

    /// A message banner in the danger tone.
    pub fn banner(self, message: &str) -> El {
        row()
            .w_full()
            .px(14.0)
            .py(12.0)
            .gap(10.0)
            .items_start()
            .radius(RADIUS)
            .fill(self.danger.surface)
            .border(1.0, self.danger.border)
            .child(icon(&crate::icons::ALERT, 17.0).color(self.danger.ink))
            .child(
                text(message)
                    .font(TextStyle::new(13.0, 500.0).lh(18.0))
                    .color(self.danger.ink)
                    .w(0.0)
                    .grow(1.0)
                    .wrap()
                    .key("error")
                    .role("alert"),
            )
    }
}

impl WebAppState {
    pub(crate) fn t<'a>(&self, en: &'a str, es: &'a str) -> &'a str {
        if self.spanish { es } else { en }
    }
}

pub(crate) fn scroll(key: &str) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
}

/// Content centred in the reading column with the pane's side padding.
pub(crate) fn column(narrow: bool) -> El {
    col()
        .w_full()
        .max_w(READ_WIDTH + if narrow { 40.0 } else { 96.0 })
        .px(if narrow { 20.0 } else { 48.0 })
}
