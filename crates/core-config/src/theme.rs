//! Theme tokens: Obsidian's default dark and light palettes, and custom themes that override a
//! few tokens over a built-in base.
//!
//! The token names match the ones the shell paints with, so a theme file and the code that draws
//! a theme agree. Colors are sRGB hex strings; converting them to the engine's linear light is
//! the view's job, not the core's.

use std::fmt;
use std::str::FromStr;

use toml::Table;

use crate::error::{ConfigError, Result};
use crate::reader;
use crate::warn::{Loaded, Warnings};

/// Name of the built-in dark palette, used when the settings name no theme.
pub const DEFAULT_THEME: &str = "obsidian-dark";

/// One sRGB color with an alpha channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    /// Opaque unless the theme asks for transparency.
    pub alpha: u8,
}

impl Rgba {
    /// An opaque color.
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha: 255,
        }
    }

    /// A color with an explicit alpha channel.
    pub const fn with_alpha(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    /// Parses `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, with or without the leading `#`.
    pub fn parse(value: &str) -> std::result::Result<Self, ColorError> {
        let digits = value.strip_prefix('#').unwrap_or(value);
        let invalid = || ColorError {
            value: value.to_owned(),
        };
        // Check every digit up front: `u8::from_str_radix` would otherwise accept a sign such as
        // the `+` in `#+10000`.
        if !digits
            .chars()
            .all(|character| character.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        let mut channels = [0u8, 0, 0, 255];
        match digits.len() {
            3 | 4 => {
                for (index, character) in digits.chars().enumerate() {
                    let nibble = character.to_digit(16).ok_or_else(invalid)?;
                    channels[index] = (nibble * 17) as u8;
                }
            }
            6 | 8 => {
                for index in 0..digits.len() / 2 {
                    channels[index] = u8::from_str_radix(&digits[index * 2..index * 2 + 2], 16)
                        .map_err(|_| invalid())?;
                }
            }
            _ => return Err(invalid()),
        }
        Ok(Self {
            red: channels[0],
            green: channels[1],
            blue: channels[2],
            alpha: channels[3],
        })
    }

    /// WCAG relative luminance of the RGB channels in sRGB.
    pub fn luminance(self) -> f32 {
        fn linear(channel: u8) -> f32 {
            let channel = f32::from(channel) / 255.0;
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.red) + 0.7152 * linear(self.green) + 0.0722 * linear(self.blue)
    }

    /// WCAG contrast of a foreground (`self`) over `background`. A translucent foreground
    /// is composited in linear light, as in the app. The background is treated as opaque.
    pub fn contrast_ratio(self, background: Self) -> f32 {
        let bg = background.luminance();
        let fg = bg + (self.luminance() - bg) * (f32::from(self.alpha) / 255.0);
        (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05)
    }

    /// The color as `#rrggbb`, or `#rrggbbaa` when it is not opaque.
    pub fn to_hex(self) -> String {
        if self.alpha == 255 {
            format!("#{:02x}{:02x}{:02x}", self.red, self.green, self.blue)
        } else {
            format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                self.red, self.green, self.blue, self.alpha
            )
        }
    }
}

impl fmt::Display for Rgba {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl FromStr for Rgba {
    type Err = ColorError;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        Self::parse(value)
    }
}

/// Text that is not a hex color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorError {
    value: String,
}

impl fmt::Display for ColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "expected a hex color such as #1e1e1e, found `{}`",
            self.value
        )
    }
}

impl std::error::Error for ColorError {}

/// Colors of the Markdown roles a note draws: the title, headings, emphasis and the inline marks.
///
/// A role left `None` follows the interface token [`MarkdownColors::fallback`] names, so a theme
/// that only sets `[colors]`, an older theme file and the Obsidian presets keep their neutral
/// ink while a preset such as Gruvbox Material gives every role a hue of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownColors {
    /// The note's own title above its text.
    pub title: Option<Rgba>,
    pub h1: Option<Rgba>,
    pub h2: Option<Rgba>,
    pub h3: Option<Rgba>,
    pub h4: Option<Rgba>,
    pub h5: Option<Rgba>,
    pub h6: Option<Rgba>,
    pub bold: Option<Rgba>,
    pub italic: Option<Rgba>,
    /// Text inside `<u>...</u>`.
    pub underline: Option<Rgba>,
    /// Text inside `~~...~~`.
    pub strike: Option<Rgba>,
    /// Text of inline code; it sits on `code_bg`.
    pub code_text: Option<Rgba>,
    /// Surface behind `==highlighted==` text, which keeps `text_normal` ink.
    pub highlight_bg: Option<Rgba>,
    /// Ink of a `#tag`.
    pub tag_text: Option<Rgba>,
    /// The stroke under a link, which may differ from the link's own ink.
    pub link_underline: Option<Rgba>,
    /// The rail beside a quote.
    pub quote_border: Option<Rgba>,
    /// Bullets and list numbers.
    pub list_marker: Option<Rgba>,
}

/// The highlight surface a theme gets when it names none: a warm wash that keeps the theme's
/// body text readable, never the accent.
const HIGHLIGHT_DARK: Rgba = Rgba::rgb(0x46, 0x3b, 0x1f);
const HIGHLIGHT_LIGHT: Rgba = Rgba::rgb(0xfd, 0xe8, 0x9a);

macro_rules! markdown_roles {
    ($($role:ident => $fallback:literal),+ $(,)?) => {
        impl MarkdownColors {
            /// Every Markdown role's TOML key, in editor order.
            pub const fn roles() -> &'static [&'static str] {
                &[$(stringify!($role)),+]
            }

            /// The role's own color, or `None` when it follows its fallback.
            pub fn get(&self, role: &str) -> Option<Option<Rgba>> {
                match role {
                    $(stringify!($role) => Some(self.$role),)+
                    _ => None,
                }
            }

            /// The slot of one role by its TOML key.
            pub fn get_mut(&mut self, role: &str) -> Option<&mut Option<Rgba>> {
                match role {
                    $(stringify!($role) => Some(&mut self.$role),)+
                    _ => None,
                }
            }

            /// The interface token a role follows while it has no color of its own. `highlight_bg`
            /// names none: it falls back to a warm wash chosen by the theme's brightness.
            pub fn fallback(role: &str) -> Option<&'static str> {
                match role {
                    $(stringify!($role) => Some($fallback).filter(|token: &&str| !token.is_empty()),)+
                    _ => None,
                }
            }
        }
    };
}

markdown_roles!(
    title => "text_normal",
    h1 => "text_normal",
    h2 => "text_normal",
    h3 => "text_normal",
    h4 => "text_normal",
    h5 => "text_normal",
    h6 => "text_muted",
    bold => "text_normal",
    italic => "text_normal",
    underline => "text_normal",
    strike => "text_faint",
    code_text => "text_normal",
    highlight_bg => "",
    tag_text => "accent",
    link_underline => "link",
    quote_border => "accent",
    list_marker => "text_faint",
);

/// Everything the shell paints, named as Obsidian names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    /// Editor and note surface.
    pub bg_primary: Rgba,
    /// Ribbon, sidebars and the tab bar.
    pub bg_secondary: Rgba,
    /// Inline code and fenced code block background.
    pub code_bg: Rgba,
    /// Pane dividers, table rules and control outlines.
    pub border: Rgba,
    pub text_normal: Rgba,
    pub text_muted: Rgba,
    pub text_faint: Rgba,
    /// Interactive purple: caret, links and the quote rule.
    pub accent: Rgba,
    pub link: Rgba,
    pub item_active: Rgba,
    pub item_hover: Rgba,
    pub tab_active: Rgba,
    /// The Markdown roles, read from the optional `[markdown]` table.
    pub markdown: MarkdownColors,
}

impl Default for Theme {
    fn default() -> Self {
        Self::obsidian_dark()
    }
}

/// Metadata for a palette shipped with Margen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
}

macro_rules! palette_tokens {
    ($($token:ident),+ $(,)?) => {
        /// The complete set of palette keys, in editor order.
        pub const fn tokens() -> &'static [&'static str] {
            &[$(stringify!($token)),+]
        }

        /// Reads one token by its TOML key.
        pub fn token(&self, name: &str) -> Option<Rgba> {
            match name {
                $(stringify!($token) => Some(self.$token),)+
                _ => None,
            }
        }

        /// Edits one token by its TOML key.
        pub fn token_mut(&mut self, name: &str) -> Option<&mut Rgba> {
            match name {
                $(stringify!($token) => Some(&mut self.$token),)+
                _ => None,
            }
        }
    };
}

impl Theme {
    palette_tokens!(
        bg_primary,
        bg_secondary,
        code_bg,
        tab_active,
        text_normal,
        text_muted,
        text_faint,
        accent,
        link,
        border,
        item_hover,
        item_active
    );

    /// Obsidian's default dark theme, the values Margen's shell was built against. Faint text is
    /// `#858585` rather than Obsidian's `#666666`, so it keeps 4.5:1 contrast on the note surface.
    pub fn obsidian_dark() -> Self {
        Self {
            bg_primary: Rgba::rgb(0x1e, 0x1e, 0x1e),
            bg_secondary: Rgba::rgb(0x26, 0x26, 0x26),
            code_bg: Rgba::rgb(0x2a, 0x2a, 0x2a),
            border: Rgba::rgb(0x36, 0x36, 0x36),
            text_normal: Rgba::rgb(0xda, 0xda, 0xda),
            text_muted: Rgba::rgb(0xb3, 0xb3, 0xb3),
            text_faint: Rgba::rgb(0x85, 0x85, 0x85),
            accent: Rgba::rgb(0xa8, 0x8b, 0xfa),
            link: Rgba::rgb(0xa8, 0x8b, 0xfa),
            item_active: Rgba::rgb(0x36, 0x36, 0x36),
            item_hover: Rgba::rgb(0x2a, 0x2a, 0x2a),
            tab_active: Rgba::rgb(0x1e, 0x1e, 0x1e),
            markdown: MarkdownColors::default(),
        }
    }

    /// Obsidian's default light theme.
    ///
    /// The neutrals are Obsidian's documented base colors: white, `#f6f6f6`, `#f5f5f5` for code,
    /// `#e4e4e4`, `#222222` and `#5c5c5c`. Faint text is `#767676` rather than Obsidian's
    /// `#ababab`, so counts, placeholders and captions keep 4.5:1 contrast on white. The accent is Obsidian's purple `#7852ee`,
    /// which keeps AA contrast on white where the lighter dark-theme accent does not.
    pub fn obsidian_light() -> Self {
        Self {
            bg_primary: Rgba::rgb(0xff, 0xff, 0xff),
            bg_secondary: Rgba::rgb(0xf6, 0xf6, 0xf6),
            code_bg: Rgba::rgb(0xf5, 0xf5, 0xf5),
            border: Rgba::rgb(0xe4, 0xe4, 0xe4),
            text_normal: Rgba::rgb(0x22, 0x22, 0x22),
            text_muted: Rgba::rgb(0x5c, 0x5c, 0x5c),
            text_faint: Rgba::rgb(0x76, 0x76, 0x76),
            accent: Rgba::rgb(0x78, 0x52, 0xee),
            link: Rgba::rgb(0x78, 0x52, 0xee),
            item_active: Rgba::rgb(0xe4, 0xe4, 0xe4),
            item_hover: Rgba::rgb(0xef, 0xef, 0xef),
            tab_active: Rgba::rgb(0xff, 0xff, 0xff),
            markdown: MarkdownColors::default(),
        }
    }

    /// Gruvbox Material's hard dark surfaces and material foregrounds, matching Obsidian's
    /// Material Gruvbox theme: unified `#1d2021` chrome, `#3c3836` borders and code surfaces,
    /// `#7daea3` aqua-blue accent and links, and per-role Material Markdown hues.
    pub fn gruvbox_material_dark_hard() -> Self {
        Self {
            bg_primary: Rgba::rgb(0x1d, 0x20, 0x21),
            bg_secondary: Rgba::rgb(0x1d, 0x20, 0x21),
            code_bg: Rgba::rgb(0x3c, 0x38, 0x36),
            border: Rgba::rgb(0x3c, 0x38, 0x36),
            text_normal: Rgba::rgb(0xd4, 0xbe, 0x98),
            text_muted: Rgba::rgb(0xbd, 0xae, 0x93),
            text_faint: Rgba::rgb(0xa8, 0x99, 0x84),
            accent: Rgba::rgb(0x7d, 0xae, 0xa3),
            link: Rgba::rgb(0x7d, 0xae, 0xa3),
            item_active: Rgba::rgb(0x33, 0x32, 0x2e),
            item_hover: Rgba::rgb(0x2b, 0x2b, 0x29),
            tab_active: Rgba::rgb(0x1d, 0x20, 0x21),
            markdown: MarkdownColors {
                title: Some(Rgba::rgb(0xe7, 0x8a, 0x4e)),
                h1: Some(Rgba::rgb(0xea, 0x69, 0x62)),
                h2: Some(Rgba::rgb(0xe7, 0x8a, 0x4e)),
                h3: Some(Rgba::rgb(0xa9, 0xb6, 0x65)),
                h4: Some(Rgba::rgb(0x89, 0xb4, 0x82)),
                h5: Some(Rgba::rgb(0x7d, 0xae, 0xa3)),
                h6: Some(Rgba::rgb(0xd3, 0x86, 0x9b)),
                bold: Some(Rgba::rgb(0xe7, 0x8a, 0x4e)),
                italic: Some(Rgba::rgb(0x89, 0xb4, 0x82)),
                code_text: Some(Rgba::rgb(0x7d, 0xae, 0xa3)),
                highlight_bg: Some(Rgba::rgb(0xe7, 0x8a, 0x4e)),
                tag_text: Some(Rgba::rgb(0x89, 0xb4, 0x82)),
                link_underline: Some(Rgba::with_alpha(0x7d, 0xae, 0xa3, 0x00)),
                quote_border: Some(Rgba::rgb(0x7d, 0xae, 0xa3)),
                list_marker: Some(Rgba::rgb(0xd3, 0x86, 0x9b)),
                ..MarkdownColors::default()
            },
        }
    }

    pub const fn presets() -> &'static [ThemePreset] {
        &[
            ThemePreset {
                id: DEFAULT_THEME,
                name: "Obsidian Dark",
                dark: true,
            },
            ThemePreset {
                id: "obsidian-light",
                name: "Obsidian Light",
                dark: false,
            },
            ThemePreset {
                id: "gruvbox-material-dark-hard",
                name: "Gruvbox Material Dark Hard",
                dark: true,
            },
        ]
    }

    /// A built-in palette by the name a settings file uses, or `None` for a custom theme.
    pub fn builtin(name: &str) -> Option<Self> {
        match name {
            DEFAULT_THEME => Some(Self::obsidian_dark()),
            "obsidian-light" => Some(Self::obsidian_light()),
            "gruvbox-material-dark-hard" => Some(Self::gruvbox_material_dark_hard()),
            _ => None,
        }
    }

    /// The color a Markdown role draws with: its own, or the token it falls back to.
    pub fn markdown_color(&self, role: &str) -> Option<Rgba> {
        let own = self.markdown.get(role)?;
        Some(own.unwrap_or_else(|| self.markdown_fallback(role)))
    }

    /// What a role draws with while it has no color of its own.
    pub fn markdown_fallback(&self, role: &str) -> Rgba {
        match MarkdownColors::fallback(role).and_then(|token| self.token(token)) {
            Some(color) => color,
            None if self.is_dark() => HIGHLIGHT_DARK,
            None => HIGHLIGHT_LIGHT,
        }
    }

    /// Picks dark chrome when white has more contrast on the main surface than black.
    pub fn is_dark(&self) -> bool {
        self.bg_primary.luminance() < 0.179
    }

    /// Writes a theme as TOML. With a recognized base, only differing tokens are written.
    pub fn to_toml(&self, base: Option<&str>) -> String {
        use std::fmt::Write as _;
        let mut source = String::new();
        let base = base.and_then(|id| {
            let palette = Self::builtin(id)?;
            let _ = writeln!(source, "base = \"{id}\"\n");
            Some(palette)
        });
        source.push_str("[colors]\n");
        for key in Self::tokens() {
            let Some(value) = self.token(key) else {
                continue;
            };
            if base.as_ref().and_then(|palette| palette.token(key)) != Some(value) {
                let _ = writeln!(source, "{key} = \"{value}\"");
            }
        }
        // A role is written when it has a color of its own that the base does not share.
        let mut roles = String::new();
        for role in MarkdownColors::roles() {
            let Some(Some(value)) = self.markdown.get(role) else {
                continue;
            };
            if base.as_ref().and_then(|palette| palette.markdown.get(role)) != Some(Some(value)) {
                let _ = writeln!(roles, "{role} = \"{value}\"");
            }
        }
        if !roles.is_empty() {
            source.push_str("\n[markdown]\n");
            source.push_str(&roles);
        }
        source
    }
}

/// Loads a custom theme, falling back to `fallback` for every token it does not set.
///
/// The file may name its base and overrides tokens under `[colors]`:
///
/// ```toml
/// base = "obsidian-dark"
///
/// [colors]
/// accent = "#ff7b72"
///
/// [markdown]
/// h1 = "#ea6962"
/// ```
///
/// A `base` naming a built-in palette wins over `fallback`. Without one, the caller's selection
/// is used, usually `Appearance::builtin_theme`, so a custom theme follows the light or dark
/// mode. An unknown base, an unknown token and a malformed color become warnings instead of
/// failing the load.
pub fn load_theme(source: &str, fallback: &Theme) -> Result<Loaded<Theme>> {
    let (theme, _) = load_theme_with_base(source, fallback)?;
    Ok(theme)
}

/// Also returns the name of the explicitly declared base, if it is a built-in palette.
/// Editors can use it to reset a token to its original built-in value.
pub fn load_theme_with_base(
    source: &str,
    fallback: &Theme,
) -> Result<(Loaded<Theme>, Option<String>)> {
    let mut root: Table =
        toml::from_str(source).map_err(|error| ConfigError::Parse(error.to_string()))?;
    let mut warnings = Warnings::default();

    let base = reader::take::<Option<String>>(&mut warnings, "", &mut root, "base", None);
    let mut theme = match &base {
        None => fallback.clone(),
        Some(name) => match Theme::builtin(name) {
            Some(theme) => theme,
            None => {
                warnings.invalid(
                    "base",
                    format!("unknown built-in theme `{name}`; using the fallback"),
                );
                fallback.clone()
            }
        },
    };

    let mut colors = reader::table(&mut warnings, "", &mut root, "colors");
    for (name, value) in std::mem::take(&mut colors) {
        let key = reader::path("colors", &name);
        let Some(token) = theme.token_mut(&name) else {
            warnings.unknown(key);
            continue;
        };
        match value.as_str().map(Rgba::parse) {
            Some(Ok(color)) => *token = color,
            Some(Err(error)) => {
                warnings.invalid(key, format!("{error}; keeping the fallback value"))
            }
            None => warnings.invalid(
                key,
                format!(
                    "expected a hex color string, found {}; keeping the fallback value",
                    value.type_str()
                ),
            ),
        }
    }

    // `[markdown]` is optional: a theme written before it existed keeps its base's roles.
    let mut markdown = reader::table(&mut warnings, "", &mut root, "markdown");
    for (name, value) in std::mem::take(&mut markdown) {
        let key = reader::path("markdown", &name);
        let Some(slot) = theme.markdown.get_mut(&name) else {
            warnings.unknown(key);
            continue;
        };
        match value.as_str().map(Rgba::parse) {
            Some(Ok(color)) => *slot = Some(color),
            Some(Err(error)) => {
                warnings.invalid(key, format!("{error}; keeping the fallback value"))
            }
            None => warnings.invalid(
                key,
                format!(
                    "expected a hex color string, found {}; keeping the fallback value",
                    value.type_str()
                ),
            ),
        }
    }

    reader::unknown(&mut warnings, "", &root);
    let known_base = base.filter(|name| Theme::builtin(name).is_some());
    Ok((
        Loaded {
            value: theme,
            warnings: warnings.finish(),
        },
        known_base,
    ))
}
