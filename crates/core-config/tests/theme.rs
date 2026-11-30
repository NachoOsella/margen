use core_config::{ColorError, DEFAULT_THEME, Rgba, Theme, WarningKind, load_theme};

fn color(value: &str) -> Rgba {
    Rgba::parse(value).unwrap_or_else(|error| panic!("`{value}`: {error}"))
}

#[test]
fn dark_theme_matches_the_shells_tokens() {
    let theme = Theme::obsidian_dark();
    assert_eq!(theme.bg_primary.to_hex(), "#1e1e1e");
    assert_eq!(theme.bg_secondary.to_hex(), "#262626");
    assert_eq!(theme.border.to_hex(), "#363636");
    assert_eq!(theme.text_normal.to_hex(), "#dadada");
    assert_eq!(theme.text_muted.to_hex(), "#b3b3b3");
    assert_eq!(theme.text_faint.to_hex(), "#666666");
    assert_eq!(theme.accent.to_hex(), "#a88bfa");
    assert_eq!(theme.link.to_hex(), "#a88bfa");
    assert_eq!(theme.item_active.to_hex(), "#363636");
    assert_eq!(theme.item_hover.to_hex(), "#2a2a2a");
    assert_eq!(theme.tab_active.to_hex(), "#1e1e1e");
}

#[test]
fn light_theme_uses_obsidians_light_neutrals() {
    let theme = Theme::obsidian_light();
    assert_eq!(theme.bg_primary.to_hex(), "#ffffff");
    assert_eq!(theme.bg_secondary.to_hex(), "#f6f6f6");
    assert_eq!(theme.border.to_hex(), "#e4e4e4");
    assert_eq!(theme.text_normal.to_hex(), "#222222");
    assert_eq!(theme.text_muted.to_hex(), "#5c5c5c");
    assert_eq!(theme.text_faint.to_hex(), "#ababab");
    assert_eq!(theme.accent.to_hex(), "#7852ee");
    assert_eq!(theme.link.to_hex(), "#7852ee");
    assert_ne!(theme, Theme::obsidian_dark());
}

#[test]
fn looks_up_the_built_in_palettes_by_name() {
    assert_eq!(Theme::builtin(DEFAULT_THEME), Some(Theme::obsidian_dark()));
    assert_eq!(
        Theme::builtin("obsidian-light"),
        Some(Theme::obsidian_light())
    );
    assert_eq!(Theme::builtin("nord"), None);
    assert_eq!(Theme::default(), Theme::obsidian_dark());
}

#[test]
fn parses_hex_colors() {
    assert_eq!(color("#1e1e1e"), Rgba::rgb(0x1e, 0x1e, 0x1e));
    assert_eq!(color("1E1E1E"), Rgba::rgb(0x1e, 0x1e, 0x1e));
    assert_eq!(color("#fff"), Rgba::rgb(0xff, 0xff, 0xff));
    assert_eq!(color("#abcd"), Rgba::with_alpha(0xaa, 0xbb, 0xcc, 0xdd));
    assert_eq!(color("#11223344"), Rgba::with_alpha(0x11, 0x22, 0x33, 0x44));
    assert_eq!(Rgba::rgb(1, 2, 3).to_hex(), "#010203");
    assert_eq!(Rgba::with_alpha(1, 2, 3, 4).to_hex(), "#01020304");
    assert_eq!(color("#A88BFA").to_string(), "#a88bfa");
}

#[test]
fn rejects_text_that_is_not_a_hex_color() {
    for value in [
        "", "#", "#12", "#12345", "#1234567", "#zzzzzz", "##fff", "red",
    ] {
        assert!(
            Rgba::parse(value).is_err(),
            "`{value}` should not parse as a color"
        );
    }
    let error: ColorError = Rgba::parse("red").expect_err("not a color");
    assert!(error.to_string().contains("red"));
}

#[test]
fn overrides_only_the_tokens_a_theme_sets() {
    let loaded = load_theme(
        r##"
base = "obsidian-light"

[colors]
accent = "#ff0000"
link = "#00ff00"
bg_primary = "#fafafa"
"##,
    )
    .expect("valid TOML");

    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let theme = loaded.value;
    let base = Theme::obsidian_light();
    assert_eq!(theme.accent, Rgba::rgb(0xff, 0, 0));
    assert_eq!(theme.link, Rgba::rgb(0, 0xff, 0));
    assert_eq!(theme.bg_primary, Rgba::rgb(0xfa, 0xfa, 0xfa));
    assert_eq!(theme.text_normal, base.text_normal);
    assert_eq!(theme.border, base.border);
}

#[test]
fn defaults_a_custom_theme_to_the_dark_palette() {
    let loaded = load_theme("[colors]\nborder = \"#123456\"\n").expect("valid TOML");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.border, Rgba::rgb(0x12, 0x34, 0x56));
    assert_eq!(loaded.value.bg_primary, Theme::obsidian_dark().bg_primary);
}

#[test]
fn reports_unknown_tokens_colors_and_bases() {
    let loaded = load_theme(
        r##"
base = "nord"
name = "my theme"

[colors]
accent = "not-a-color"
made_up = "#ffffff"
bg_secondary = 12
"##,
    )
    .expect("invalid theme values are warnings");

    let base = Theme::obsidian_dark();
    assert_eq!(loaded.value.accent, base.accent);
    assert_eq!(loaded.value.bg_secondary, base.bg_secondary);
    for key in [
        "base",
        "name",
        "colors.accent",
        "colors.made_up",
        "colors.bg_secondary",
    ] {
        assert!(
            loaded.warnings.iter().any(|warning| warning.key == key),
            "no warning for `{key}` in {:?}",
            loaded.warnings
        );
    }
    assert!(
        loaded
            .warnings
            .iter()
            .filter(|warning| warning.key.starts_with("colors."))
            .all(|warning| warning.kind == WarningKind::InvalidValue
                || warning.kind == WarningKind::UnknownKey)
    );
}

#[test]
fn a_colors_table_of_the_wrong_type_keeps_the_base() {
    let loaded = load_theme("colors = \"#ffffff\"\n").expect("valid TOML");
    assert_eq!(loaded.value, Theme::obsidian_dark());
    assert_eq!(
        loaded
            .warnings
            .iter()
            .find(|warning| warning.key == "colors")
            .map(|warning| warning.kind),
        Some(WarningKind::InvalidValue)
    );
}

#[test]
fn text_that_is_not_toml_is_an_error() {
    assert!(load_theme("[colors\naccent = ").is_err());
}
