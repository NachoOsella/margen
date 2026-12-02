//! Margen's visual tokens: Obsidian's default dark and light themes, in sRGB hex.
//!
//! Rune works in linear light, so every token is decoded through `rune::color::hex`. Views take a
//! [`Theme`] rather than reading the constants, which keeps a light theme or a user theme later a
//! matter of building another value. The palette itself comes from `core-config`: the vault's
//! `[appearance]` chooses between the built-in palettes and the mode, and the `[editor]` metrics
//! travel with the notes, so changing a setting applies to the next frame without a restart.

use core_config::Settings;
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
}

fn hex(value: &str) -> Color {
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
        let palette = config.appearance.builtin_theme(system_dark);
        let dark = config.appearance.is_dark(system_dark);
        Self {
            bg_primary: convert(palette.bg_primary),
            bg_secondary: convert(palette.bg_secondary),
            border: convert(palette.border),
            text_normal: convert(palette.text_normal),
            text_muted: convert(palette.text_muted),
            text_faint: convert(palette.text_faint),
            accent: convert(palette.accent),
            link: convert(palette.link),
            item_active: convert(palette.item_active),
            item_hover: convert(palette.item_hover),
            tab_active: convert(palette.tab_active),
            code_bg: convert(palette.code_bg),
            warning: if dark { hex("#e0b252") } else { hex("#8f6400") },
            dark,
            ui_size: config.appearance.ui_font_size,
            note_size: config.editor.font_size,
            note_line: config.editor.font_size * config.editor.line_height,
            readable_width: config.editor.line_width,
            readable_line_length: config.editor.readable_line_length,
            modal_border: if dark { hex("#3f3f3f") } else { hex("#d0d0d0") },
            search_match: hex("#f0c674").alpha(0.30),
            snippet_bg: if dark {
                hex("#ffffff").alpha(0.035)
            } else {
                hex("#000000").alpha(0.03)
            },
            input_bg: if dark { hex("#2a2a2a") } else { hex("#f4f4f5") },
            text_error: hex("#e93147"),
            graph_node: hex("#8a8a8a"),
            graph_edge: if dark { hex("#3a3a3a") } else { hex("#d0d0d0") },
            bg_elevated: if dark { hex("#252525") } else { hex("#ffffff") },
            tint: if dark {
                hex("#ffffff").alpha(0.06)
            } else {
                hex("#000000").alpha(0.045)
            },
            accent_soft: convert(palette.accent).alpha(if dark { 0.16 } else { 0.10 }),
            shadow: Color::BLACK.alpha(if dark { 0.5 } else { 0.14 }),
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
        TextStyle::new(self.ui_size, weight).lh(self.ui_size * UI_LINE / UI_SIZE)
    }

    /// Note body text.
    pub fn note(&self, weight: f32) -> TextStyle {
        TextStyle::new(self.note_size, weight).lh(self.note_line)
    }

    /// The scroll-away scrim under a modal.
    pub fn scrim(&self) -> Color {
        Color::BLACK.alpha(if self.dark { 0.6 } else { 0.32 })
    }
}

fn convert(value: core_config::Rgba) -> Color {
    hex(&value.to_hex())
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
pub const TAB_WIDTH: f32 = 200.0;
pub const TAB_MIN_WIDTH: f32 = 90.0;
pub const TAB_NATURAL_MIN_WIDTH: f32 = 130.0;
pub const TAB_RADIUS: f32 = 6.0;
pub const STATUS_HEIGHT: f32 = 24.0;
pub const STATUS_RADIUS: f32 = 6.0;

/// Settings modal: Obsidian sizes it to the window and caps it, with a fixed nav rail.
pub const SETTINGS_WIDTH_FRACTION: f32 = 0.8;
pub const SETTINGS_MAX_WIDTH: f32 = 1000.0;
pub const SETTINGS_HEIGHT_FRACTION: f32 = 0.85;
pub const SETTINGS_MAX_HEIGHT: f32 = 1000.0;
pub const SETTINGS_NAV_WIDTH: f32 = 200.0;
pub const SETTINGS_NAV_ITEM_HEIGHT: f32 = 30.0;
pub const SETTINGS_NAV_PAD: f32 = 14.0;
pub const SETTINGS_PAD: f32 = 28.0;
pub const SETTINGS_ROW_PAD: f32 = 12.0;
pub const SETTINGS_RADIUS: f32 = 8.0;
pub const SETTINGS_TITLE_SIZE: f32 = 20.0;
pub const SETTINGS_NAME_SIZE: f32 = 15.0;
pub const SETTINGS_DESCRIPTION_SIZE: f32 = 13.0;
/// The Obsidian toggle: a 36 by 20 pill with a 16-point knob.
pub const TOGGLE_WIDTH: f32 = 36.0;
pub const TOGGLE_HEIGHT: f32 = 20.0;
pub const TOGGLE_KNOB: f32 = 16.0;
/// Text fields, dropdown triggers and sliders in a settings row.
pub const CONTROL_HEIGHT: f32 = 30.0;
pub const CONTROL_RADIUS: f32 = 4.0;
pub const SLIDER_WIDTH: f32 = 180.0;
pub const SLIDER_HIT_HEIGHT: f32 = 24.0;
pub const SLIDER_BAR: f32 = 4.0;
pub const SLIDER_KNOB: f32 = 14.0;

// The GitHub sync panel.
pub const SYNC_WIDTH: f32 = 560.0;
pub const SYNC_MAX_HEIGHT: f32 = 620.0;
pub const SYNC_RADIUS: f32 = 8.0;
pub const SYNC_HEADER_HEIGHT: f32 = 46.0;
pub const SYNC_PAD: f32 = 22.0;
pub const SYNC_BUTTON_HEIGHT: f32 = 30.0;
pub const SYNC_LABEL_WIDTH: f32 = 96.0;
pub const SYNC_CODE_SIZE: f32 = 22.0;

// The quick switcher and the command palette share one modal.
pub const PALETTE_WIDTH: f32 = 700.0;
pub const PALETTE_TOP: f32 = 100.0;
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

pub const UI_SIZE: f32 = 13.0;
pub const UI_LINE: f32 = 18.0;
/// Small UI labels: panel headers, count badges and graph labels.
pub const UI_SMALL_SIZE: f32 = 11.0;
pub const UI_SMALL_LINE: f32 = 15.0;
pub const H1_SIZE: f32 = 26.0;
pub const H2_SIZE: f32 = 22.0;
pub const TABLE_SIZE: f32 = 13.0;
pub const TABLE_LINE: f32 = 18.0;

/// Small UI text: panel headers and graph labels.
pub fn ui_small(weight: f32) -> TextStyle {
    TextStyle::new(UI_SMALL_SIZE, weight).lh(UI_SMALL_LINE)
}

/// The inline note title above the document.
pub fn inline_title() -> TextStyle {
    TextStyle::new(26.0, 600.0).lh(33.0)
}

/// Headings use Inter SemiBold, the heaviest face Rune bundles.
pub fn h1() -> TextStyle {
    TextStyle::new(H1_SIZE, 600.0).lh(32.0)
}

pub fn h2() -> TextStyle {
    TextStyle::new(H2_SIZE, 600.0).lh(28.0)
}

pub fn h3() -> TextStyle {
    TextStyle::new(18.0, 600.0).lh(24.0)
}

pub fn h4() -> TextStyle {
    TextStyle::new(16.0, 600.0).lh(22.0)
}

pub fn h5() -> TextStyle {
    TextStyle::new(14.0, 600.0).lh(20.0)
}

pub fn h6() -> TextStyle {
    TextStyle::new(13.0, 600.0).lh(18.0)
}

pub fn table(weight: f32) -> TextStyle {
    TextStyle::new(TABLE_SIZE, weight).lh(TABLE_LINE)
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

/// A settings page title.
pub fn settings_title() -> TextStyle {
    TextStyle::new(SETTINGS_TITLE_SIZE, 600.0).lh(26.0)
}

/// A setting's name.
pub fn settings_name() -> TextStyle {
    TextStyle::new(SETTINGS_NAME_SIZE, 400.0).lh(20.0)
}

/// The description under a setting's name.
pub fn settings_description() -> TextStyle {
    TextStyle::new(SETTINGS_DESCRIPTION_SIZE, 400.0).lh(18.0)
}

/// A hotkey chip.
pub fn settings_kbd() -> TextStyle {
    mono(11.0)
}

/// The nav group title and the version line.
pub fn settings_caption() -> TextStyle {
    TextStyle::new(12.0, 500.0).lh(16.0)
}

/// Section headers inside a pane, such as "Linked mentions".
pub fn section_header() -> TextStyle {
    TextStyle::new(12.0, 600.0).lh(18.0).tracking(0.4)
}
