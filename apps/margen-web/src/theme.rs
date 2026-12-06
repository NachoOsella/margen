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
pub(crate) const RADIUS_SM: f32 = 6.0;
pub(crate) const RADIUS: f32 = 8.0;
pub(crate) const RADIUS_LG: f32 = 12.0;
/// Width of the reading column.
pub(crate) const READ_WIDTH: f32 = 860.0;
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
    pub item_active: Color,
    pub nav_active_ink: Color,
    pub nav_hover_ink: Color,
    pub tab_active_ink: Color,
    pub code_bg: Color,
    pub code_head: Color,
    pub code_ink: Color,
    pub quote: Color,
    pub headings: [Color; 6],
    pub bold: Color,
    pub italic: Color,
    pub link: Color,
    pub link_external: Color,
    pub tag_ink: Color,
    pub tag_bg: Color,
    pub marker: Color,
    pub checkbox: Color,
    pub highlight_bg: Color,
    pub highlight_fg: Color,
    pub table_head: Color,
    pub table_odd: Color,
    pub table_even: Color,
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
        if light {
            let (coral, amber, green, teal) =
                (c("#C14A4A"), c("#C35E0A"), c("#6C782E"), c("#45707A"));
            let accent = c("#45707A");
            Self {
                light,
                bg: c("#F9F5D7"),
                sidebar: c("#EBDBB2"),
                surface: c("#FBF1C7"),
                elevated: c("#FBF1C7"),
                input: c("#F2E5BC"),
                line: c("#D5C4A1"),
                line_strong: c("#BDAE93"),
                ink: c("#654735"),
                muted: c("#73513C"),
                faint: c("#8C674F"),
                accent,
                accent_hover: c("#4C7A5D"),
                accent_press: c("#395D66"),
                on_accent: c("#F9F5D7"),
                accent_soft: accent.alpha(0.12),
                hover: c("#E5D5AC"),
                press: c("#D5C4A1"),
                item_active: c("#DFCFA4"),
                nav_active_ink: c("#45707A"),
                nav_hover_ink: c("#C14A4A"),
                tab_active_ink: c("#C14A4A"),
                code_bg: c("#EBDBB2"),
                code_head: c("#E2D1A5"),
                code_ink: c("#45707A"),
                quote: c("#EBDBB2").alpha(0.60),
                headings: [
                    c("#C14A4A"),
                    c("#C35E0A"),
                    c("#6C782E"),
                    c("#4C7A5D"),
                    c("#45707A"),
                    c("#945E80"),
                ],
                bold: c("#C35E0A"),
                italic: c("#4C7A5D"),
                link: c("#45707A"),
                link_external: c("#945E80"),
                tag_ink: c("#4C7A5D"),
                tag_bg: c("#EBDBB2"),
                marker: c("#945E80"),
                checkbox: c("#7C6F64"),
                highlight_bg: c("#C35E0A"),
                highlight_fg: c("#F9F5D7"),
                table_head: c("#BDAE93").alpha(0.40),
                table_odd: c("#EBDBB2").alpha(0.70),
                table_even: c("#EBDBB2").alpha(0.20),
                scrim: c("#3C3836").alpha(0.28),
                shadow: c("#3C3836").alpha(0.14),
                green,
                amber,
                coral,
                blue: teal,
                again: tone(coral, c("#A42A36"), 0.10, 0.42),
                hard: tone(amber, c("#9E4A06"), 0.11, 0.48),
                good: tone(green, c("#525C20"), 0.11, 0.45),
                easy: tone(teal, c("#32555E"), 0.10, 0.45),
                danger: tone(coral, c("#A42A36"), 0.08, 0.35),
            }
        } else {
            let (coral, amber, green, teal) =
                (c("#EA6962"), c("#E78A4E"), c("#A9B665"), c("#7DAEA3"));
            let accent = c("#7DAEA3");
            Self {
                light,
                bg: c("#1D2021"),
                sidebar: c("#1D2021"),
                surface: c("#282828"),
                elevated: c("#282828"),
                input: c("#282828"),
                line: c("#3C3836"),
                line_strong: c("#504945"),
                ink: c("#D4BE98"),
                muted: c("#BDAE93"),
                faint: c("#A89984"),
                accent,
                accent_hover: c("#89B482"),
                accent_press: c("#68998E"),
                on_accent: c("#1D2021"),
                accent_soft: accent.alpha(0.14),
                hover: c("#2B2B29"),
                press: c("#3C3836"),
                item_active: c("#33322E"),
                nav_active_ink: c("#89B482"),
                nav_hover_ink: c("#EA6962"),
                tab_active_ink: c("#EA6962"),
                code_bg: c("#3C3836"),
                code_head: c("#32302F"),
                code_ink: c("#7DAEA3"),
                quote: c("#3C3836").alpha(0.25),
                headings: [
                    c("#EA6962"),
                    c("#E78A4E"),
                    c("#A9B665"),
                    c("#89B482"),
                    c("#7DAEA3"),
                    c("#D3869B"),
                ],
                bold: c("#E78A4E"),
                italic: c("#89B482"),
                link: c("#7DAEA3"),
                link_external: c("#D3869B"),
                tag_ink: c("#89B482"),
                tag_bg: c("#3C3836"),
                marker: c("#D3869B"),
                checkbox: c("#A89984"),
                highlight_bg: c("#E78A4E"),
                highlight_fg: c("#1D2021"),
                table_head: c("#282828").alpha(0.30),
                table_odd: c("#504945").alpha(0.40),
                table_even: c("#504945").alpha(0.20),
                scrim: c("#000000").alpha(0.5),
                shadow: c("#000000").alpha(0.45),
                green,
                amber,
                coral,
                blue: teal,
                again: tone(coral, c("#EA6962"), 0.12, 0.45),
                hard: tone(amber, c("#E78A4E"), 0.12, 0.45),
                good: tone(green, c("#A9B665"), 0.12, 0.45),
                easy: tone(teal, c("#7DAEA3"), 0.12, 0.45),
                danger: tone(coral, c("#EA6962"), 0.10, 0.38),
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
