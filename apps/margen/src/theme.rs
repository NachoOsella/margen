//! Margen's visual tokens: Obsidian's default dark theme, in sRGB hex.
//!
//! Rune works in linear light, so every token is decoded through `rune::color::hex`. Views take a
//! [`Theme`] rather than reading the constants, which keeps a light theme or a user theme later a
//! matter of building another value.

use rune::{Color, Family, TextStyle};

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
}

fn hex(value: &str) -> Color {
    rune::color::hex(value).expect("theme tokens are valid sRGB hex")
}

impl Theme {
    pub fn obsidian_dark() -> Self {
        Self {
            bg_primary: hex("#1e1e1e"),
            bg_secondary: hex("#262626"),
            border: hex("#363636"),
            text_normal: hex("#dadada"),
            text_muted: hex("#b3b3b3"),
            text_faint: hex("#666666"),
            accent: hex("#a88bfa"),
            link: hex("#a88bfa"),
            item_active: hex("#363636"),
            item_hover: hex("#2a2a2a"),
            tab_active: hex("#1e1e1e"),
            code_bg: hex("#2a2a2a"),
        }
    }
}

/// Obsidian's readable line width, with the note centered inside wider panes.
pub const READABLE_WIDTH: f32 = 700.0;

/// Layout dimensions shared by the shell views. Keeping them here keeps the ribbon, explorer,
/// tabs and status box in one scale when they change.
pub const RIBBON_WIDTH: f32 = 44.0;
pub const RIBBON_BUTTON: f32 = 32.0;
pub const RIBBON_GAP: f32 = 6.0;
pub const SIDEBAR_WIDTH: f32 = 260.0;
pub const SIDEBAR_HEADER_HEIGHT: f32 = 40.0;
pub const SIDEBAR_TOOLBAR_HEIGHT: f32 = 30.0;
pub const SIDEBAR_FOOTER_HEIGHT: f32 = 30.0;
pub const BUTTON_SIZE: f32 = 28.0;
pub const ICON_SIZE: f32 = 16.0;
pub const TOOLBAR_BUTTON_SIZE: f32 = 26.0;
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

pub const UI_SIZE: f32 = 13.0;
pub const UI_LINE: f32 = 18.0;
pub const NOTE_SIZE: f32 = 16.0;
pub const NOTE_LINE: f32 = 24.0;
pub const H1_SIZE: f32 = 26.0;
pub const H2_SIZE: f32 = 22.0;
pub const TABLE_SIZE: f32 = 13.0;
pub const TABLE_LINE: f32 = 18.0;

/// UI text: tabs, tree rows, breadcrumbs and buttons.
pub fn ui(weight: f32) -> TextStyle {
    TextStyle::new(UI_SIZE, weight).lh(UI_LINE)
}

/// Note body text.
pub fn note(weight: f32) -> TextStyle {
    TextStyle::new(NOTE_SIZE, weight).lh(NOTE_LINE)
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

pub fn property_heading() -> TextStyle {
    TextStyle::new(15.0, 600.0).lh(22.0)
}
