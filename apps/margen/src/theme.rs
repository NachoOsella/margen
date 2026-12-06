//! Converts the vault's sRGB palette and typography settings into Rune styles.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use core_config::{Rgba, Settings, Theme as Palette};
use rune::{Color, Family, Shadow, TextStyle};

/// Everything the shell paints, named as Obsidian names it.
pub struct Theme {
    /// Editor and note surface.
    pub bg_primary: Color,
    /// Ribbon, sidebars and the tab bar.
    pub bg_secondary: Color,
    /// Pane dividers, table rules and control outlines.
    pub border: Color,
    pub text_normal: Color,
    pub text_muted: Color,
    pub text_faint: Color,
    /// Interactive purple: caret, links and the quote rule.
    pub accent: Color,
    pub link: Color,
    pub item_active: Color,
    pub item_hover: Color,
    pub tab_active: Color,
    /// Inline code behind slightly smaller monospace text.
    pub code_bg: Color,
    /// A conflict or an invalid value in the settings.
    pub warning: Color,
    /// Whether the palette is the dark one, for the few colors Obsidian does not token.
    pub dark: bool,
    /// UI text size in points, from `[appearance]`.
    pub ui_size: f32,
    /// Note text size and line height in points, from `[editor]`.
    pub note_size: f32,
    pub note_line: f32,
    pub ui_family: Family,
    pub note_family: Family,
    pub code_family: Family,
    pub code_size: f32,
    /// Widest a line of note text may get, and whether that limit applies.
    pub readable_width: f32,
    pub readable_line_length: bool,
    /// The palette modal's outline, a step lighter than the pane dividers.
    pub modal_border: Color,
    /// Behind a search match: a soft yellow, shared with the backlinks panel.
    pub search_match: Color,
    /// Card behind one backlink context line.
    pub snippet_bg: Color,
    /// Form fields inside a sidebar, such as the search box.
    pub input_bg: Color,
    /// Invalid input, such as a search query that does not parse.
    pub text_error: Color,
    /// Graph view: dots for notes and the hairlines between them.
    pub graph_node: Color,
    pub graph_edge: Color,
    /// Menus, popovers and modals: one step above the surface they float over.
    pub bg_elevated: Color,
    /// A soft fill that reads on either palette: pills, keycaps and table headers.
    pub tint: Color,
    /// The accent at low strength, behind a selected or highlighted control.
    pub accent_soft: Color,
    /// Drop shadows under floating surfaces.
    pub shadow: Color,
    /// Text and icons drawn on a solid accent fill, at AA contrast against it.
    pub on_accent: Color,
    /// The solid accent fill under the pointer and while pressed, shifted away from `on_accent`
    /// so the contrast only grows.
    pub accent_hover: Color,
    pub accent_press: Color,
    /// Secondary buttons: a restrained raised surface and its hover and press steps.
    pub control_bg: Color,
    pub control_hover: Color,
    pub control_press: Color,
    /// The recessed track of a segmented control and the raised pill of its active segment.
    pub track: Color,
    pub raised: Color,
    /// Destructive actions.
    pub danger: Color,
    /// Active tab title ink in the focused pane and in an unfocused split pane.
    pub tab_active_ink: Color,
    pub tab_unfocused_ink: Color,
    /// Close glyph ink on the active tab.
    pub tab_close_ink: Color,
    /// Active and hovered file-tree row inks.
    pub nav_active_ink: Color,
    pub nav_hover_ink: Color,
    /// Icon glyph ink under the pointer.
    pub icon_hover_ink: Color,
    /// Attachment badge (e.g. `PDF`) ink and surface in the file tree.
    pub badge_ink: Color,
    pub badge_bg: Color,
    /// Markdown table surface tones and corner radius.
    pub table_head_bg: Color,
    pub table_odd_bg: Color,
    pub table_even_bg: Color,
    pub table_hover_bg: Color,
    pub table_radius: f32,
    /// Active-line highlight in Live Preview and text selection wash.
    pub cursor_line: Color,
    pub selection_bg: Color,
    /// The Markdown roles a note draws with, resolved against their fallbacks.
    pub md: MarkdownInk,
    /// Inks of highlighted code tokens, each at AA on `code_bg`.
    pub syntax: SyntaxInk,
}

/// The note's Markdown roles as Rune colors. Text roles are lifted to AA on the surface they
/// sit on, so a custom theme with a dim choice still reads.
#[derive(Clone, Copy, Debug)]
pub struct MarkdownInk {
    pub title: Color,
    /// H1 to H6.
    pub headings: [Color; 6],
    pub bold: Color,
    pub italic: Color,
    pub underline: Color,
    pub strike: Color,
    /// Inline code ink and the surface behind it.
    pub code: Color,
    pub highlight_bg: Color,
    /// Ink drawn over `highlight_bg`: `bg_primary` or `text_normal`, whichever reads better.
    pub highlight_fg: Color,
    /// A `#tag`: its ink, its chip fill, and its corner radius.
    pub tag: Color,
    pub tag_bg: Color,
    pub tag_radius: f32,
    pub link_underline: Color,
    /// External URL ink (matches `link` unless the palette gives external links their own hue).
    pub external_link: Color,
    pub quote: Color,
    pub quote_bg: Color,
    pub list_marker: Color,
    /// Task checkboxes: sharp hollow-inset squares in Material Gruvbox, rounded ticks otherwise.
    pub square_checkbox: bool,
    pub checkbox_color: Color,
    pub checklist_done: Color,
}

/// One color per class of highlighted code token.
#[derive(Clone, Copy, Debug)]
pub struct SyntaxInk {
    pub keyword: Color,
    pub function: Color,
    pub string: Color,
    pub number: Color,
    pub property: Color,
}

/// WCAG contrast of two opaque colors, in the linear light Rune composites in.
pub(crate) fn contrast_ratio(foreground: Color, background: Color) -> f32 {
    let (a, b) = (foreground.luminance(), background.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `ink`, moved toward `toward` in small steps until it reaches `min` contrast on `surface`.
/// A color that already reads is returned unchanged, so a preset's chosen hue is kept.
pub(crate) fn legible(ink: Color, surface: Color, toward: Color, min: f32) -> Color {
    let mut color = ink;
    let mut step = 0.0;
    while contrast_ratio(color, surface) < min && step < 1.0 {
        step += 0.05;
        color = ink.mix(toward, step);
    }
    color
}

pub(crate) fn hex(value: &str) -> Color {
    rune::color::hex(value).expect("theme tokens are valid sRGB hex")
}

impl Theme {
    /// Obsidian's default dark theme, the values Margen's shell was built against.
    pub fn obsidian_dark() -> Self {
        Self::from_config(&Settings::default(), true)
    }

    /// The tokens for a vault's settings. `system_dark` is the operating system's preference,
    /// used when the vault asks the palette to follow it.
    pub fn from_config(config: &Settings, system_dark: bool) -> Self {
        Self::from_palette(config, &config.appearance.builtin_theme(system_dark))
    }

    pub fn from_palette(config: &Settings, palette: &Palette) -> Self {
        let dark = palette.is_dark();
        let bg_primary = convert(palette.bg_primary);
        let bg_secondary = convert(palette.bg_secondary);
        let border = convert(palette.border);
        let text_normal = convert(palette.text_normal);
        let accent = convert(palette.accent);
        let ui_family = font_family(&config.appearance.ui_font, FontRole::Text);
        let text_error = if dark { hex("#ff8390") } else { hex("#ad2438") };
        let bg_elevated = bg_primary.mix(border, if dark { 0.23 } else { 0.03 });
        let on_accent = on_fill(accent);
        // Lighter under dark text and darker under white text, so hover never lowers contrast.
        let away = if on_accent == Color::WHITE {
            Color::BLACK
        } else {
            Color::WHITE
        };
        let control_bg = if dark {
            bg_elevated.mix(text_normal, 0.012)
        } else {
            bg_primary
        };
        let code_bg = convert(palette.code_bg);
        let text_muted = convert(palette.text_muted);
        let text_faint = convert(palette.text_faint);
        let link = convert(palette.link);
        let item_active = convert(palette.item_active);
        let item_hover = convert(palette.item_hover);
        let gruvbox = palette.bg_primary == Rgba::rgb(0x1d, 0x20, 0x21)
            && palette.text_normal == Rgba::rgb(0xd4, 0xbe, 0x98);
        let md = markdown_ink(palette, bg_primary, code_bg, text_normal, gruvbox);
        let syntax = syntax_ink(palette, dark, code_bg, text_normal);
        let (
            tab_active_ink,
            tab_unfocused_ink,
            tab_close_ink,
            nav_active_ink,
            nav_hover_ink,
            icon_hover_ink,
            badge_ink,
            badge_bg,
            table_head_bg,
            table_odd_bg,
            table_even_bg,
            table_hover_bg,
            table_radius,
            cursor_line,
            selection_bg,
        ) = if gruvbox {
            (
                hex("#ea6962"),
                hex("#e78a4e"),
                hex("#e78a4e"),
                hex("#89b482"),
                hex("#ea6962"),
                hex("#ea6962"),
                hex("#e78a4e").alpha(0.9),
                Color::TRANSPARENT,
                hex("#282828").alpha(0.25),
                hex("#504945").alpha(0.40),
                hex("#504945").alpha(0.20),
                hex("#504945"),
                0.0,
                hex("#3c3836").alpha(0.50),
                hex("#ea6962").alpha(0.45),
            )
        } else {
            let tint = text_normal.alpha(if dark { 0.07 } else { 0.05 });
            (
                text_normal,
                text_muted,
                text_faint,
                text_normal,
                text_normal,
                text_normal,
                text_faint,
                tint,
                tint,
                Color::TRANSPARENT,
                Color::TRANSPARENT,
                item_hover,
                8.0,
                Color::TRANSPARENT,
                accent.alpha(0.25),
            )
        };
        Self {
            bg_primary,
            bg_secondary,
            border,
            text_normal,
            text_muted,
            text_faint,
            accent,
            link,
            item_active,
            item_hover,
            tab_active: convert(palette.tab_active),
            code_bg,
            warning: if dark { hex("#e0b252") } else { hex("#8f6400") },
            dark,
            ui_size: config.appearance.ui_font_size,
            note_size: config.editor.font_size,
            note_line: config.editor.font_size * config.editor.line_height,
            ui_family,
            note_family: if config.appearance.text_font.trim().is_empty() {
                ui_family
            } else {
                font_family(&config.appearance.text_font, FontRole::Text)
            },
            code_family: font_family(&config.appearance.code_font, FontRole::Code),
            code_size: config.appearance.code_font_size,
            readable_width: config.editor.line_width,
            readable_line_length: config.editor.readable_line_length,
            modal_border: border.mix(text_normal, if dark { 0.025 } else { 0.12 }),
            search_match: hex("#f0c674").alpha(0.30),
            snippet_bg: text_normal.alpha(0.035),
            input_bg: bg_secondary.mix(border, if dark { 0.22 } else { 0.10 }),
            text_error,
            graph_node: bg_primary.mix(text_normal, if dark { 0.42 } else { 0.70 }),
            graph_edge: border.mix(text_normal, if dark { 0.01 } else { 0.12 }),
            bg_elevated,
            tint: text_normal.alpha(if dark { 0.07 } else { 0.05 }),
            accent_soft: accent.alpha(if dark { 0.16 } else { 0.10 }),
            shadow: Color::BLACK
                .mix(bg_secondary, 0.16)
                .alpha(if dark { 0.50 } else { 0.20 }),
            on_accent,
            accent_hover: accent.mix(away, if dark { 0.10 } else { 0.12 }),
            accent_press: accent.mix(away, if dark { 0.20 } else { 0.24 }),
            control_bg,
            control_hover: control_bg.mix(text_normal, if dark { 0.022 } else { 0.035 }),
            control_press: control_bg.mix(text_normal, if dark { 0.045 } else { 0.07 }),
            track: if dark {
                bg_primary.mix(Color::BLACK, 0.30)
            } else {
                bg_secondary.mix(text_normal, 0.06)
            },
            raised: if dark {
                bg_elevated.mix(text_normal, 0.055)
            } else {
                bg_primary
            },
            danger: text_error,
            tab_active_ink,
            tab_unfocused_ink,
            tab_close_ink,
            nav_active_ink,
            nav_hover_ink,
            icon_hover_ink,
            badge_ink,
            badge_bg,
            table_head_bg,
            table_odd_bg,
            table_even_bg,
            table_hover_bg,
            table_radius,
            cursor_line,
            selection_bg,
            md,
            syntax,
        }
    }

    /// The drop shadow under a menu or a hover card.
    pub fn menu_shadow(&self) -> Shadow {
        Shadow {
            x: 0.0,
            y: 6.0,
            blur: 20.0,
            spread: 0.0,
            color: self.shadow,
            inset: false,
        }
    }

    /// The deeper drop shadow under a modal dialog.
    pub fn modal_shadow(&self) -> Shadow {
        Shadow {
            x: 0.0,
            y: 16.0,
            blur: 48.0,
            spread: 0.0,
            color: self.shadow.alpha(if self.dark { 0.55 } else { 0.2 }),
            inset: false,
        }
    }

    /// UI text: tabs, tree rows, breadcrumbs and buttons.
    pub fn ui(&self, weight: f32) -> TextStyle {
        self.ui_at(self.ui_size, weight)
            .lh(self.ui_size * UI_LINE / UI_SIZE)
    }

    pub fn ui_at(&self, size: f32, weight: f32) -> TextStyle {
        TextStyle::new(size, weight).family(self.ui_family)
    }

    pub fn ui_small(&self, weight: f32) -> TextStyle {
        self.scaled(ui_small(weight))
    }

    /// A free UI style in the configured interface family, scaled with `ui_font_size` so a
    /// larger interface keeps the same proportions between labels, rows and captions.
    fn scaled(&self, style: TextStyle) -> TextStyle {
        let factor = self.ui_size / UI_SIZE;
        let line = if style.line_height > 0.0 {
            style.line_height
        } else {
            style.size * 1.25
        };
        let mut scaled = style.family(self.ui_family);
        scaled.size = (style.size * factor * 2.0).round() / 2.0;
        scaled.lh((line * factor).round())
    }

    /// Status bar counts and quiet captions.
    pub fn status(&self) -> TextStyle {
        self.scaled(status())
    }

    pub fn palette_input(&self) -> TextStyle {
        self.scaled(palette_input())
    }

    pub fn palette_row(&self) -> TextStyle {
        self.scaled(palette_row())
    }

    pub fn palette_meta(&self) -> TextStyle {
        self.scaled(palette_meta())
    }

    pub fn palette_footer(&self) -> TextStyle {
        self.scaled(palette_footer())
    }

    pub fn section_header(&self) -> TextStyle {
        self.scaled(section_header())
    }

    pub fn property_heading(&self) -> TextStyle {
        self.scaled(property_heading())
    }

    /// Ink for an added line in a diff, the counterpart of `danger` for a removed one: a green
    /// for each appearance, since the accent can be any hue (amber, purple) and reads as neither.
    pub fn added(&self) -> Color {
        if self.dark {
            hex("#8ade96")
        } else {
            hex("#1a7334")
        }
    }

    /// A row's hover and keyboard-focus fill on a raised surface (a menu, a dropdown). The
    /// note's `item_hover` can match `bg_elevated` in some palettes, so this one is derived from
    /// the surface it sits on and always shows.
    pub fn menu_hover(&self) -> Color {
        self.bg_elevated
            .mix(self.text_normal, if self.dark { 0.09 } else { 0.07 })
    }

    /// The keyboard focus ring every control without its own focus style draws: a thin neutral
    /// stroke, never the accent, so Tab shows where it is without a halo.
    pub fn focus_ring_color(&self) -> Color {
        self.text_muted.alpha(0.8)
    }

    /// The shell's tooltips: an elevated card in the palette's own surface and ink, a hairline
    /// edge, a soft shadow and keycaps on a faint tint. Keyboard focus shows no tooltip, so
    /// tabbing through the ribbon stays quiet.
    pub fn help_look(&self) -> rune::HelpLook {
        rune::HelpLook::system(self.dark)
            .fill(self.bg_elevated)
            .ink(self.text_normal)
            .ring(1.0, self.modal_border)
            .radius(6.0)
            .padding(8.0, 5.0)
            .font(self.scaled(TextStyle::new(12.0, 450.0).lh(16.0)))
            .max_width(Some(320.0))
            .gap(6.0)
            .margin(6.0)
            .delay(0.45)
            .skip_delay(0.3)
            .on_focus(false)
            .fade(0.08, 0.06, 0.97)
            .shadows([Shadow {
                x: 0.0,
                y: 4.0,
                blur: 14.0,
                spread: 0.0,
                color: self.shadow.alpha(if self.dark { 0.45 } else { 0.14 }),
                inset: false,
            }])
            .keycaps(
                self.tint,
                self.text_muted,
                self.scaled(TextStyle::new(10.5, 550.0).lh(11.0)),
                false,
            )
            .keycap_shape(17.0, 4.5, 4.0, 3.0, 8.0)
            .keycap_icon(rune::HelpKey::modifier_icon)
    }

    /// A raised keyboard key: a soft fill with a heavier bottom edge, sized for `font`.
    pub fn keycap(&self, label: impl Into<String>) -> rune::El {
        rune::el()
            .h(20.0)
            .min_w(20.0)
            .px(6.0)
            .radius(5.0)
            .fill(self.raised)
            .border_sides([1.0, 1.0, 2.0, 1.0], self.modal_border)
            .center()
            .child(
                rune::text(label.into())
                    .font(self.scaled(TextStyle::new(11.5, 500.0).lh(14.0)))
                    .color(self.text_muted)
                    .nowrap(),
            )
    }

    /// Note body text.
    pub fn note(&self, weight: f32) -> TextStyle {
        TextStyle::new(self.note_size, weight)
            .family(self.note_family)
            .lh(self.note_line)
    }

    /// A heading, sized from the note text so a larger note keeps `title > h1 > ... > h4 >=
    /// body` and the levels stay apart at any size.
    pub fn heading(&self, level: u8) -> TextStyle {
        let index = usize::from(level.clamp(1, 6)) - 1;
        let size = half_round(self.note_size * HEADING_SCALE[index]);
        TextStyle::new(size, 600.0)
            .family(self.note_family)
            .lh((size * HEADING_LINE[index]).round())
    }

    /// The inline note title above the document, a step above H1.
    pub fn note_title(&self) -> TextStyle {
        let size = half_round(self.note_size * TITLE_SCALE);
        TextStyle::new(size, 600.0)
            .family(self.note_family)
            .lh((size * 1.22).round())
    }

    /// Table cells, a little under the note text so a row of columns still fits.
    pub fn table_text(&self, weight: f32) -> TextStyle {
        let size = half_round((self.note_size * 0.92).clamp(13.5, 28.0));
        TextStyle::new(size, weight)
            .family(self.note_family)
            .lh((size * 1.45).round())
    }

    /// Code inside a note: the configured code size, scaled with the note text so code keeps
    /// its ratio to the prose around it when the note grows or shrinks.
    pub fn note_code(&self) -> TextStyle {
        let factor = self.note_size / core_config::Editor::default().font_size;
        self.mono_at(half_round(self.code_size * factor).max(8.0))
    }

    /// A body `#tag` pill's text.
    pub fn tag_size(&self) -> f32 {
        (self.note_size * 0.85).round()
    }

    /// The side of a task checkbox in a note, in both Live Preview and Reading view.
    pub fn task_marker(&self) -> f32 {
        (self.note_size * 0.92).clamp(14.0, 24.0).round()
    }

    /// The diameter of a bullet dot.
    pub fn bullet_dot(&self) -> f32 {
        (self.note_size * 0.32).clamp(5.0, 8.0).round()
    }

    /// The line height of interface text at the configured size.
    fn ui_line(&self) -> f32 {
        (self.ui_size * UI_LINE / UI_SIZE).round()
    }

    /// One row of the file tree and the other sidebar lists: the interface line plus room.
    pub fn tree_row_height(&self) -> f32 {
        (self.ui_line() + 8.0).max(TREE_ROW_HEIGHT)
    }

    /// The status box's height.
    pub fn status_height(&self) -> f32 {
        (self.status().line_height + 10.0).max(STATUS_HEIGHT)
    }

    /// One row of a menu.
    pub fn menu_row_height(&self) -> f32 {
        (self.ui_line() + 10.0).max(MENU_ROW_HEIGHT)
    }

    /// How much larger the interface is than the 13 px it was laid out at.
    pub fn ui_scale(&self) -> f32 {
        self.ui_size / UI_SIZE
    }

    pub fn code(&self) -> TextStyle {
        self.mono_at(self.code_size)
    }

    pub fn mono_at(&self, size: f32) -> TextStyle {
        mono(size).family(self.code_family)
    }

    /// The scroll-away scrim under a modal.
    pub fn scrim(&self) -> Color {
        Color::BLACK.alpha(if self.dark { 0.6 } else { 0.32 })
    }
}

/// Sizes of H1 to H6 and the note title as multiples of the note text.
const HEADING_SCALE: [f32; 6] = [1.70, 1.42, 1.22, 1.08, 1.00, 0.94];
const HEADING_LINE: [f32; 6] = [1.25, 1.30, 1.35, 1.40, 1.45, 1.45];
const TITLE_SCALE: f32 = 1.85;

fn half_round(size: f32) -> f32 {
    (size * 2.0).round() / 2.0
}

fn markdown_ink(
    palette: &Palette,
    bg: Color,
    code_bg: Color,
    text: Color,
    gruvbox: bool,
) -> MarkdownInk {
    let role = |name: &str| {
        convert(
            palette
                .markdown_color(name)
                .expect("every Markdown role resolves"),
        )
    };
    let read = |name: &str| legible(role(name), bg, text, 4.5);
    let tag = role("tag_text");
    let tag_bg = if gruvbox {
        code_bg
    } else {
        bg.mix(tag, 0.10)
    };
    let highlight_bg = role("highlight_bg");
    let highlight_fg = if contrast_ratio(bg, highlight_bg) > contrast_ratio(text, highlight_bg) {
        bg
    } else {
        text
    };
    let external_link = if gruvbox {
        legible(hex("#d3869b"), bg, text, 4.5)
    } else {
        convert(palette.link)
    };
    let quote_bg = if gruvbox {
        hex("#3c3836").alpha(0.25)
    } else {
        text.alpha(if palette.is_dark() { 0.035 } else { 0.03 })
    };
    MarkdownInk {
        title: read("title"),
        headings: ["h1", "h2", "h3", "h4", "h5", "h6"].map(read),
        bold: read("bold"),
        italic: read("italic"),
        underline: read("underline"),
        strike: read("strike"),
        code: legible(role("code_text"), code_bg, text, 4.5),
        highlight_bg,
        highlight_fg,
        tag: legible(tag, tag_bg, text, 4.5),
        tag_bg,
        tag_radius: if gruvbox { 6.0 } else { 999.0 },
        link_underline: role("link_underline"),
        external_link,
        quote: role("quote_border"),
        quote_bg,
        list_marker: read("list_marker"),
        square_checkbox: gruvbox,
        checkbox_color: if gruvbox {
            hex("#a89984")
        } else {
            convert(palette.accent)
        },
        checklist_done: if gruvbox {
            hex("#d5c4a1").alpha(0.55)
        } else {
            convert(palette.text_muted)
        },
    }
}

fn syntax_ink(palette: &Palette, dark: bool, code_bg: Color, text: Color) -> SyntaxInk {
    // A preset that gives its headings hues of their own lends them to code, so keywords,
    // strings and numbers read apart; a neutral preset keeps the accent and amber pairing.
    let own = |name: &str| palette.markdown.get(name).flatten().map(convert);
    let calm = |color: Color, amount: f32| color.mix(text, amount);
    let accent = convert(palette.accent);
    let link = convert(palette.link);
    let amber = if dark { hex("#e0b252") } else { hex("#8f6400") };
    let muted = convert(palette.text_muted);
    let read = |color: Color| legible(color, code_bg, text, 4.5);
    SyntaxInk {
        keyword: read(own("h1").unwrap_or_else(|| calm(accent, if dark { 0.18 } else { 0.10 }))),
        function: read(calm(link, if dark { 0.48 } else { 0.38 })),
        string: read(own("italic").unwrap_or_else(|| calm(amber, if dark { 0.30 } else { 0.12 }))),
        number: read(own("h6").unwrap_or_else(|| calm(amber, if dark { 0.08 } else { 0.0 }))),
        property: read(own("h5").unwrap_or_else(|| calm(muted, 0.4))),
    }
}

pub(crate) fn convert(value: Rgba) -> Color {
    let decode = |channel| rune::color::srgb_decode(f32::from(channel) / 255.0);
    Color {
        r: decode(value.red),
        g: decode(value.green),
        b: decode(value.blue),
        a: f32::from(value.alpha) / 255.0,
    }
}

/// What a font list is for: it picks the stack a configured name falls back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FontRole {
    /// Interface and note text.
    Text,
    Code,
}

/// Interface text after the configured family. Rune bundles Inter at 400, 500 and 600, so the
/// list starts there and every platform gets the same crisp face; the rest cover glyphs Inter
/// lacks with each desktop's own sans.
const TEXT_STACK: &[&str] = &[
    "Inter",
    "Adwaita Sans",
    "Cantarell",
    "Noto Sans",
    "Liberation Sans",
    "SF Pro Text",
    "Helvetica Neue",
    "Segoe UI",
];

/// Code after the configured family, ending in the platform's monospace.
const CODE_STACK: &[&str] = &[
    "JetBrains Mono",
    "JetBrainsMono Nerd Font",
    "Adwaita Mono",
    "Fira Code",
    "FiraCode Nerd Font",
    "IBM Plex Mono",
    "SF Mono",
    "Cascadia Mono",
    "Consolas",
    "DejaVu Sans Mono",
    "ui-monospace",
];

const GENERIC_FAMILIES: &[&str] = &[
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "emoji",
    "math",
];

/// A family name reduced to the letters and digits that identify it: case, spaces, hyphens and
/// underscores do not distinguish `JetBrains Mono` from `JetBrainsMono`.
fn normalize_family(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The normalized name with a Nerd Font suffix spelled out, so `jetbrainsmononf` and
/// `jetbrainsmononerd font` compare equal.
fn canonical_nerd(name: &str) -> String {
    let normalized = normalize_family(name);
    for (short, long) in [
        ("nfm", "nerdfontmono"),
        ("nfp", "nerdfontpropo"),
        ("nf", "nerdfont"),
    ] {
        if let Some(base) = normalized.strip_suffix(short)
            && !base.is_empty()
        {
            return format!("{base}{long}");
        }
    }
    normalized
}

/// The installed families whose name this preference names, best match first.
///
/// Fontconfig lists a Nerd Font build under a short alias as well (`JetBrainsMono NF` for
/// `JetBrainsMono Nerd Font`), and the alias is not an OpenType family name, so Rune registers
/// only the long one. Matching through [`canonical_nerd`] finds the registered name the user
/// meant, and an exact name that is installed always wins.
pub(crate) fn installed_matches(name: &str) -> Vec<&'static str> {
    let name = name.trim().trim_matches(|c| c == '"' || c == '\'');
    if name.is_empty() {
        return Vec::new();
    }
    let families = rune::text::installed_families();
    let mut exact: Vec<&'static str> = Vec::new();
    let mut aliased: Vec<&'static str> = Vec::new();
    let wanted = canonical_nerd(name);
    let lowered = name.to_lowercase();
    for family in families {
        let installed = family.name();
        if installed.eq_ignore_ascii_case(name) {
            exact.push(installed);
        } else if canonical_nerd(installed) == wanted && !lowered.is_empty() {
            aliased.push(installed);
        }
    }
    // A shorter name is the build's plain face; `… Nerd Font Mono` and `… Propo` come after it.
    aliased.sort_by_key(|family| family.len());
    exact.extend(aliased);
    exact
}

/// The CSS family list Rune resolves for a configured font preference: the installed family the
/// preference names (its exact spelling, so a short alias reaches the registered face), the
/// preference as written, each followed by its Nerd Font build, then the role's stack. A family
/// that is not installed falls through to the next one instead of to the system's generic sans.
/// The resolved list for `name`, interned so a per-frame read costs one lookup.
pub(crate) fn interned_stack(name: &str, role: FontRole) -> &'static str {
    const MAX_FAMILIES: usize = 512;
    type Interned = HashMap<(FontRole, String), &'static str>;
    static NAMES: OnceLock<Mutex<Interned>> = OnceLock::new();
    let key = (role, name.trim().to_owned());
    let mut names = NAMES.get_or_init(Mutex::default).lock().unwrap();
    if let Some(list) = names.get(&key) {
        return list;
    }
    if names.len() >= MAX_FAMILIES {
        return match role {
            FontRole::Text => "\"Inter\"",
            FontRole::Code => "ui-monospace",
        };
    }
    let interned = Box::leak(build_stack(&key.1, role).into_boxed_str());
    names.insert(key, interned);
    interned
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn font_stack(name: &str, role: FontRole) -> String {
    interned_stack(name, role).to_owned()
}

fn build_stack(name: &str, role: FontRole) -> String {
    let mut families: Vec<String> = Vec::new();
    let mut push = |family: &str| {
        let family = family.trim().trim_matches(|c| c == '"' || c == '\'');
        if !family.is_empty() && !families.iter().any(|f| f.eq_ignore_ascii_case(family)) {
            families.push(family.to_owned());
        }
    };
    let name = name.trim();
    if name.len() <= FONT_LIST_MAX_BYTES {
        for family in name.split(',') {
            let family = family.trim().trim_matches(|c| c == '"' || c == '\'');
            for installed in installed_matches(family) {
                push(installed);
            }
            push(family);
            // A Nerd Font build ships under its own family name, so a configured code font
            // written without the suffix still finds the copy that is installed.
            let generic = GENERIC_FAMILIES
                .iter()
                .any(|generic| generic.eq_ignore_ascii_case(family));
            if role == FontRole::Code
                && !family.is_empty()
                && !generic
                && !family.contains("Nerd Font")
            {
                push(&format!("{} Nerd Font", family.replace(' ', "")));
                push(&format!("{family} Nerd Font"));
            }
        }
    }
    let stack = match role {
        FontRole::Text => TEXT_STACK,
        FontRole::Code => CODE_STACK,
    };
    for family in stack {
        push(family);
    }
    families
        .iter()
        .map(|family| {
            if GENERIC_FAMILIES
                .iter()
                .any(|generic| generic.eq_ignore_ascii_case(family))
            {
                family.clone()
            } else {
                format!("\"{family}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The installed family names a picker offers: every proportional face, or only monospaced ones
/// when the preference selects a code font. Sorted, with the `Nerd Font` builds' short aliases
/// left out: typing `JetBrainsMono NF` resolves to the same installed face without a duplicate.
pub(crate) fn installed_names(monospace_only: bool) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = rune::text::installed_families()
        .iter()
        .filter(|family| !monospace_only || family.monospace())
        .map(|family| family.name())
        .collect();
    names.sort_unstable_by_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Rune's named family takes a static string. Bound both the number and size of interned lists.
pub(crate) const FONT_LIST_MAX_BYTES: usize = 256;
fn font_family(name: &str, role: FontRole) -> Family {
    Family::Named(interned_stack(name, role))
}

/// Black or white, whichever reads better on `fill` by the WCAG contrast ratio.
pub(crate) fn on_fill(fill: Color) -> Color {
    let lum = fill.luminance();
    if (lum + 0.05) / 0.05 >= 1.05 / (lum + 0.05) {
        Color::BLACK.mix(fill, 0.08)
    } else {
        Color::WHITE
    }
}

/// Layout dimensions shared by the shell views. Keeping them here keeps the ribbon, explorer,
/// tabs and status box in one scale when they change.
pub const RIBBON_WIDTH: f32 = 44.0;
pub const RIBBON_BUTTON: f32 = 32.0;
pub const RIBBON_GAP: f32 = 6.0;
/// The width a sidebar opens at, and what a double press on its divider restores.
pub const SIDEBAR_WIDTH: f32 = 260.0;
/// The narrowest a sidebar can be dragged.
pub const SIDEBAR_MIN_WIDTH: f32 = 200.0;
/// Dragging the sidebar below this width collapses it.
pub const SIDEBAR_COLLAPSE_BELOW: f32 = 140.0;
/// A sidebar never takes more than half of the window.
pub const SIDEBAR_MAX_FRACTION: f32 = 0.5;
/// The narrowest a pane can be dragged.
pub const PANE_MIN_WIDTH: f32 = 300.0;
/// The narrowest a pane gets from any cause (a saved ratio, a smaller window), so it keeps its
/// tabs and a readable column. A workspace too narrow for every pane at this width shares its
/// room evenly instead.
pub const PANE_USABLE_WIDTH: f32 = 220.0;

/// The floor for each of `panes` panes in a workspace `room` points wide: never more than an
/// even share, so the floor can always be met.
pub fn pane_floor(room: f32, panes: usize) -> f32 {
    if room <= 0.0 || panes == 0 {
        return 0.0;
    }
    PANE_USABLE_WIDTH.min(room / panes as f32)
}
/// The drawn rule between two panels.
pub const DIVIDER_WIDTH: f32 = 1.0;
/// The transparent grip centered on a divider rule, wide enough to grab.
pub const DIVIDER_GRAB: f32 = 6.0;
/// How far one arrow key moves a divider.
pub const RESIZE_STEP: f32 = 16.0;
pub const RIGHT_SIDEBAR_WIDTH: f32 = 300.0;
pub const SIDEBAR_HEADER_HEIGHT: f32 = 40.0;
pub const SIDEBAR_TOOLBAR_HEIGHT: f32 = 30.0;
pub const SIDEBAR_FOOTER_HEIGHT: f32 = 30.0;
pub const BUTTON_SIZE: f32 = 28.0;
pub const ICON_SIZE: f32 = 16.0;
pub const TOOLBAR_BUTTON_SIZE: f32 = 26.0;
pub const SEARCH_FIELD_HEIGHT: f32 = 30.0;
pub const SEARCH_OPTION_SIZE: f32 = 22.0;
pub const TREE_ROW_HEIGHT: f32 = 24.0;
pub const TREE_ROW_RADIUS: f32 = 4.0;
pub const TREE_ICON: f32 = 12.0;
pub const TREE_INDENT: f32 = 16.0;
pub const TAB_STRIP_HEIGHT: f32 = 40.0;
pub const VIEW_HEADER_HEIGHT: f32 = 40.0;
pub const TAB_WIDTH: f32 = 250.0;
pub const TAB_MIN_WIDTH: f32 = 90.0;
pub const TAB_RADIUS: f32 = 10.0;
/// The key column of the Properties block, wide enough for names such as `target_publication`.
pub const PROPERTY_KEY_WIDTH: f32 = 180.0;
/// The narrowest key column, in a pane too narrow for the full one.
pub const PROPERTY_KEY_MIN_WIDTH: f32 = 88.0;

/// The key column for a pane `pane_width` wide: the full column while the values keep most of
/// the row, and a third of the note's width below that, so a narrow split still leaves its
/// values room to read and edit. `0.0` (before the first layout) gives the full column.
pub fn property_key_width(pane_width: f32) -> f32 {
    if pane_width <= 0.0 {
        return PROPERTY_KEY_WIDTH;
    }
    // The viewport's side padding.
    let content = pane_width - 48.0;
    (content * 0.32).clamp(PROPERTY_KEY_MIN_WIDTH, PROPERTY_KEY_WIDTH)
}
pub const STATUS_HEIGHT: f32 = 24.0;
pub const STATUS_RADIUS: f32 = 8.0;

/// Settings modal: Obsidian sizes it to the window and caps it, with a fixed nav rail.
pub const SETTINGS_WIDTH_FRACTION: f32 = 0.8;
pub const SETTINGS_MAX_WIDTH: f32 = 1000.0;
pub const SETTINGS_HEIGHT_FRACTION: f32 = 0.85;
pub const SETTINGS_MAX_HEIGHT: f32 = 1000.0;
/// The quiet navigation rail: wide enough for a family name, narrow enough to leave the page
/// almost the whole modal.
pub const SETTINGS_NAV_WIDTH: f32 = 224.0;
/// The rail on a window too narrow for the full width.
pub const SETTINGS_NAV_COMPACT_WIDTH: f32 = 200.0;
pub const SETTINGS_NAV_ITEM_HEIGHT: f32 = 30.0;
pub const SETTINGS_PAD: f32 = 36.0;
pub const SETTINGS_ROW_PAD: f32 = 13.0;
/// Between two sections on a settings page.
pub const SETTINGS_SECTION_GAP: f32 = 28.0;
pub const SETTINGS_RADIUS: f32 = 12.0;
/// The Obsidian toggle: a 42 by 22 capsule with a 16-point bright knob.
pub const TOGGLE_WIDTH: f32 = 42.0;
pub const TOGGLE_HEIGHT: f32 = 22.0;
pub const TOGGLE_KNOB: f32 = 16.0;
/// Text fields, dropdown triggers and sliders in a settings row.
pub const CONTROL_HEIGHT: f32 = 30.0;
pub const CONTROL_RADIUS: f32 = 6.0;
pub const SLIDER_WIDTH: f32 = 180.0;
pub const SLIDER_HIT_HEIGHT: f32 = 24.0;
pub const SLIDER_BAR: f32 = 4.0;
pub const SLIDER_KNOB: f32 = 16.0;

// The GitHub sync panel.
pub const SYNC_WIDTH: f32 = 560.0;
pub const SYNC_MAX_HEIGHT: f32 = 620.0;
pub const SYNC_RADIUS: f32 = 8.0;
pub const SYNC_HEADER_HEIGHT: f32 = 46.0;
pub const SYNC_PAD: f32 = 22.0;
pub const SYNC_BUTTON_HEIGHT: f32 = 30.0;
/// Wide enough for "Local changes" and "Pairing scope" at the largest UI size; longer
/// Spanish labels wrap inside it.
pub const SYNC_LABEL_WIDTH: f32 = 124.0;
/// Points between a sync label and its value.
pub const SYNC_LABEL_GAP: f32 = 16.0;
pub const SYNC_CODE_SIZE: f32 = 22.0;

// The quick switcher and the command palette share one modal.
pub const PALETTE_WIDTH: f32 = 700.0;
pub const PALETTE_TOP: f32 = 100.0;

/// The palette's width in a window `window_width` wide: its full width, or what the window
/// leaves inside a 16-point margin on each side.
pub fn palette_width(window_width: f32) -> f32 {
    if window_width > 0.0 {
        (window_width - 32.0).min(PALETTE_WIDTH)
    } else {
        PALETTE_WIDTH
    }
}

/// How far below the window's top a modal sits: 100 points, as Obsidian places it, or an
/// eighth of a window too short for that.
pub fn palette_top(window_height: f32) -> f32 {
    if window_height > 0.0 {
        (window_height * 0.12).clamp(32.0, PALETTE_TOP)
    } else {
        PALETTE_TOP
    }
}
pub const PALETTE_RADIUS: f32 = 8.0;
pub const PALETTE_INPUT_HEIGHT: f32 = 52.0;
pub const PALETTE_ROW_HEIGHT: f32 = 36.0;
pub const PALETTE_ROW_RADIUS: f32 = 6.0;
pub const PALETTE_MAX_ROWS: usize = 10;
pub const PALETTE_LIST_INSET: f32 = 8.0;
pub const PALETTE_FOOTER_HEIGHT: f32 = 34.0;

/// The rename and delete prompts.
pub const DIALOG_WIDTH: f32 = 440.0;
pub const DIALOG_RADIUS: f32 = 8.0;
pub const DIALOG_PAD: f32 = 20.0;

/// The explorer's context menu.
pub const MENU_WIDTH: f32 = 220.0;
pub const MENU_ROW_HEIGHT: f32 = 28.0;

/// Widest an inline PDF preview draws when readable line length is off.
pub const PDF_EMBED_WIDTH: f32 = 700.0;

pub const UI_SIZE: f32 = 13.0;
pub const UI_LINE: f32 = 18.0;
/// Small UI labels: panel headers, count badges and graph labels.
pub const UI_SMALL_SIZE: f32 = 11.0;
pub const UI_SMALL_LINE: f32 = 15.0;
/// Small UI text: panel headers and graph labels.
pub fn ui_small(weight: f32) -> TextStyle {
    TextStyle::new(UI_SMALL_SIZE, weight).lh(UI_SMALL_LINE)
}

pub fn mono(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0)
        .family(Family::Mono)
        .lh(size * 1.45)
}

pub fn status() -> TextStyle {
    TextStyle::new(12.0, 400.0).lh(16.0)
}

/// The palette's prompt: the largest text in the modal.
pub fn palette_input() -> TextStyle {
    TextStyle::new(16.0, 400.0).lh(24.0)
}

/// A quick-switcher or command-palette row.
pub fn palette_row() -> TextStyle {
    TextStyle::new(15.0, 400.0).lh(22.0)
}

/// The faint folder path after a note title, the hotkey chips and the empty state.
pub fn palette_meta() -> TextStyle {
    TextStyle::new(13.0, 400.0).lh(18.0)
}

/// The instruction line under the results.
pub fn palette_footer() -> TextStyle {
    TextStyle::new(12.0, 400.0).lh(16.0)
}

pub fn property_heading() -> TextStyle {
    TextStyle::new(15.0, 600.0).lh(22.0)
}

/// Section headers inside a pane, such as "Linked mentions".
pub fn section_header() -> TextStyle {
    TextStyle::new(12.0, 600.0).lh(18.0).tracking(0.4)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast between two opaque token colors.
    fn contrast(foreground: Color, background: Color) -> f32 {
        let (a, b) = (foreground.luminance(), background.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn a_primary_button_reads_on_the_accent_of_every_built_in_palette() {
        for preset in core_config::Theme::presets() {
            let palette = core_config::Theme::builtin(preset.id).expect("a built-in palette");
            let mut config = Settings::default();
            config.appearance.theme = preset.id.to_owned();
            let theme = Theme::from_palette(&config, &palette);
            let rest = contrast(theme.on_accent, theme.accent);
            assert!(
                rest >= 4.5,
                "{} puts its CTA text at {rest:.2}:1",
                preset.id
            );
            // The hover and press steps move away from the label, so contrast only grows.
            assert!(contrast(theme.on_accent, theme.accent_hover) >= rest);
            assert!(contrast(theme.on_accent, theme.accent_press) >= rest);
        }
    }

    /// A Nerd Font build is installed under one OpenType family name, while fontconfig also
    /// knows a short alias. Both must reach the registered face instead of Rune's generic sans.
    #[test]
    fn a_short_nerd_font_alias_resolves_to_the_installed_face() {
        let installed: Vec<&str> = rune::text::installed_families()
            .iter()
            .map(|family| family.name())
            .collect();
        let Some(face) = installed
            .iter()
            .find(|name| name.starts_with("JetBrainsMono") && name.contains("Nerd Font"))
            .copied()
        else {
            // A machine without the Nerd Font build has nothing to alias: the preference stays
            // as written and falls through to the code stack instead of naming an absent face.
            let stack = font_stack("JetBrainsMono NF", FontRole::Code);
            assert!(stack.starts_with("\"JetBrainsMono NF\""), "{stack}");
            assert!(stack.contains("\"JetBrains Mono\""), "{stack}");
            return;
        };
        for spelling in ["JetBrainsMono NF", "JetBrains Mono Nerd Font", face] {
            let stack = font_stack(spelling, FontRole::Code);
            assert!(
                stack.contains(&format!("\"{face}\"")),
                "{spelling} names the installed face in {stack}"
            );
        }

        // The alias reaches a distinct face: its advance width differs from the UI sans.
        let mono = Family::Named(Box::leak(
            font_stack("JetBrainsMono NF", FontRole::Code).into_boxed_str(),
        ));
        let sans = Family::Named(Box::leak(
            font_stack("Inter", FontRole::Text).into_boxed_str(),
        ));
        let sample = "WWWW mmmm 0123456789";
        let (mono_width, _) =
            rune::text::measure(sample, &[], TextStyle::new(13.0, 400.0).family(mono), None);
        let (sans_width, _) =
            rune::text::measure(sample, &[], TextStyle::new(13.0, 400.0).family(sans), None);
        assert!(mono_width > 0.0 && sans_width > 0.0);
        assert!(
            (mono_width - sans_width).abs() > 1.0,
            "the alias shapes like the sans ({mono_width} vs {sans_width})"
        );
    }

    #[test]
    fn added_diff_lines_read_at_aa_in_every_theme() {
        for preset in core_config::Theme::presets() {
            let palette = core_config::Theme::builtin(preset.id).expect("a built-in palette");
            let mut config = Settings::default();
            config.appearance.theme = preset.id.to_owned();
            let theme = Theme::from_palette(&config, &palette);
            let tint = theme.added().alpha(if theme.dark { 0.12 } else { 0.08 });
            for surface in [theme.bg_primary, theme.bg_elevated] {
                let row = surface.mix(tint.alpha(1.0), tint.a);
                let ratio = contrast(theme.added(), row);
                assert!(ratio >= 4.5, "{}: added line at {ratio:.2}:1", preset.id);
            }
        }
    }

    #[test]
    fn the_keyboard_focus_ring_is_neutral_and_visible_on_every_surface() {
        for preset in core_config::Theme::presets() {
            let palette = core_config::Theme::builtin(preset.id).expect("a built-in palette");
            let mut config = Settings::default();
            config.appearance.theme = preset.id.to_owned();
            let theme = Theme::from_palette(&config, &palette);
            let ring = theme.focus_ring_color();
            assert_ne!(
                ring, theme.accent,
                "{}: the ring is not the accent",
                preset.id
            );
            for (name, surface) in [
                ("note", theme.bg_primary),
                ("sidebar", theme.bg_secondary),
                ("dialog", theme.bg_elevated),
            ] {
                // The ring is drawn translucent over the surface it sits on.
                let drawn = surface.mix(ring.alpha(1.0), ring.a);
                let ratio = contrast(drawn, surface);
                assert!(
                    ratio >= 3.0,
                    "{}: ring on {name} at {ratio:.2}:1",
                    preset.id
                );
            }
        }
    }

    #[test]
    fn text_tiers_stay_readable_on_their_own_surfaces() {
        for preset in core_config::Theme::presets() {
            let palette = core_config::Theme::builtin(preset.id).expect("a built-in palette");
            let mut config = Settings::default();
            config.appearance.theme = preset.id.to_owned();
            let theme = Theme::from_palette(&config, &palette);
            for (name, ink, fill) in [
                ("body text", theme.text_normal, theme.bg_primary),
                ("row labels", theme.text_normal, theme.bg_elevated),
                ("row labels on a card", theme.text_normal, theme.control_bg),
                ("settings page labels", theme.text_normal, theme.bg_primary),
            ] {
                let ratio = contrast(ink, fill);
                assert!(ratio >= 4.5, "{}: {name} at {ratio:.2}:1", preset.id);
            }
            // A description under a row label is a supporting color, so it only needs 3:1.
            assert!(contrast(theme.text_muted, theme.bg_elevated) >= 4.5);
        }
    }
}
