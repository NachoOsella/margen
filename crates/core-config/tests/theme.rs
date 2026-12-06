use core_config::{ColorError, DEFAULT_THEME, Rgba, Theme, WarningKind, load_theme};

#[test]
fn gruvbox_material_is_dark_and_its_foregrounds_meet_aa() {
    let theme = Theme::gruvbox_material_dark_hard();
    assert_eq!(theme.bg_primary, color("#1d2021"));
    assert_eq!(theme.text_normal, color("#d4be98"));
    assert!(theme.is_dark());
    assert!(!Theme::obsidian_light().is_dark());
    for foreground in [
        theme.text_normal,
        theme.text_muted,
        theme.text_faint,
        theme.accent,
        theme.link,
    ] {
        let ratio = foreground.contrast_ratio(theme.bg_primary);
        assert!(ratio >= 4.5, "{foreground} only has {ratio}:1 contrast");
    }
    assert!((color("#fff").contrast_ratio(color("#000")) - 21.0).abs() < 0.0001);
    assert_eq!(color("#fff0").contrast_ratio(color("#000")), 1.0);
    for preset in Theme::presets() {
        assert_eq!(Theme::builtin(preset.id).unwrap().is_dark(), preset.dark);
    }
}

#[test]
fn a_theme_round_trips_with_or_without_a_base() {
    let mut theme = Theme::gruvbox_material_dark_hard();
    *theme.token_mut("accent").unwrap() = color("#a9b665cc");
    for base in [None, Some("gruvbox-material-dark-hard")] {
        let source = theme.to_toml(base);
        let (loaded, declared) =
            core_config::load_theme_with_base(&source, &Theme::obsidian_light()).unwrap();
        assert!(loaded.warnings.is_empty(), "{source}");
        assert_eq!(loaded.value, theme);
        assert_eq!(declared.as_deref(), base);
        if base.is_some() {
            assert!(
                !source.contains("bg_primary"),
                "unchanged tokens are omitted"
            );
        }
    }
}

#[test]
fn an_explicit_preset_overrides_the_mode_but_obsidian_follows_it() {
    let mut appearance = core_config::Appearance {
        theme: "gruvbox-material-dark-hard".into(),
        mode: core_config::ThemeMode::Light,
        ..Default::default()
    };
    assert_eq!(
        appearance.builtin_theme(false),
        Theme::gruvbox_material_dark_hard()
    );
    assert!(appearance.is_dark(false));
    assert_eq!(appearance.custom_theme(), None);
    for id in ["", "obsidian-dark", "obsidian-light"] {
        appearance.theme = id.into();
        assert_eq!(appearance.builtin_theme(false), Theme::obsidian_light());
    }
}

fn color(value: &str) -> Rgba {
    Rgba::parse(value).unwrap_or_else(|error| panic!("`{value}`: {error}"))
}

#[test]
fn dark_theme_matches_the_shells_tokens() {
    let theme = Theme::obsidian_dark();
    assert_eq!(theme.bg_primary.to_hex(), "#1e1e1e");
    assert_eq!(theme.bg_secondary.to_hex(), "#262626");
    assert_eq!(theme.code_bg.to_hex(), "#2a2a2a");
    assert_eq!(theme.border.to_hex(), "#363636");
    assert_eq!(theme.text_normal.to_hex(), "#dadada");
    assert_eq!(theme.text_muted.to_hex(), "#b3b3b3");
    assert_eq!(theme.text_faint.to_hex(), "#858585");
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
    assert_eq!(theme.code_bg.to_hex(), "#f5f5f5");
    assert_eq!(theme.border.to_hex(), "#e4e4e4");
    assert_eq!(theme.text_normal.to_hex(), "#222222");
    assert_eq!(theme.text_muted.to_hex(), "#5c5c5c");
    assert_eq!(theme.text_faint.to_hex(), "#767676");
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
        "", "#", "#12", "#12345", "#1234567", "#zzzzzz", "##fff", "red", "#+10000", "#-100",
        "#0x1122", "# 112233",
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
code_bg = "#eeeeee"
"##,
        &Theme::obsidian_dark(),
    )
    .expect("valid TOML");

    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let theme = loaded.value;
    let base = Theme::obsidian_light();
    assert_eq!(theme.accent, Rgba::rgb(0xff, 0, 0));
    assert_eq!(theme.link, Rgba::rgb(0, 0xff, 0));
    assert_eq!(theme.bg_primary, Rgba::rgb(0xfa, 0xfa, 0xfa));
    assert_eq!(theme.code_bg, Rgba::rgb(0xee, 0xee, 0xee));
    assert_eq!(theme.text_normal, base.text_normal);
    assert_eq!(theme.border, base.border);
}

#[test]
fn falls_back_to_the_selected_palette_without_a_base() {
    let fallback = Theme::obsidian_light();
    let loaded = load_theme("[colors]\nborder = \"#123456\"\n", &fallback).expect("valid TOML");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.border, Rgba::rgb(0x12, 0x34, 0x56));
    assert_eq!(loaded.value.bg_primary, fallback.bg_primary);
    assert_eq!(loaded.value.text_normal, fallback.text_normal);
}

#[test]
fn an_explicit_base_wins_over_the_fallback() {
    let loaded =
        load_theme("base = \"obsidian-dark\"\n", &Theme::obsidian_light()).expect("valid TOML");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value, Theme::obsidian_dark());
}

#[test]
fn reports_unknown_tokens_colors_and_bases() {
    let fallback = Theme::obsidian_light();
    let loaded = load_theme(
        r##"
base = "nord"
name = "my theme"

[colors]
accent = "not-a-color"
made_up = "#ffffff"
bg_secondary = 12
"##,
        &fallback,
    )
    .expect("invalid theme values are warnings");

    assert_eq!(loaded.value.accent, fallback.accent);
    assert_eq!(loaded.value.bg_secondary, fallback.bg_secondary);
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
fn a_colors_table_of_the_wrong_type_keeps_the_fallback() {
    let fallback = Theme::obsidian_light();
    let loaded = load_theme("colors = \"#ffffff\"\n", &fallback).expect("valid TOML");
    assert_eq!(loaded.value, fallback);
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
    assert!(load_theme("[colors\naccent = ", &Theme::obsidian_dark()).is_err());
}

#[test]
fn gruvbox_material_draws_its_roles_in_material_hues() {
    let theme = Theme::gruvbox_material_dark_hard();
    assert_eq!(theme.bg_primary, color("#1d2021"));
    assert_eq!(theme.bg_secondary, color("#1d2021"));
    assert_eq!(theme.code_bg, color("#3c3836"));
    assert_eq!(theme.accent, color("#7daea3"));
    assert_eq!(theme.link, color("#7daea3"));
    assert_eq!(theme.text_normal, color("#d4be98"));
    for (role, hex) in [
        ("title", "#e78a4e"),
        ("h1", "#ea6962"),
        ("h2", "#e78a4e"),
        ("bold", "#e78a4e"),
        ("h3", "#a9b665"),
        ("h4", "#89b482"),
        ("italic", "#89b482"),
        ("h5", "#7daea3"),
        ("code_text", "#7daea3"),
        ("h6", "#d3869b"),
        ("tag_text", "#89b482"),
        ("quote_border", "#7daea3"),
        ("list_marker", "#d3869b"),
        ("highlight_bg", "#e78a4e"),
    ] {
        assert_eq!(theme.markdown_color(role), Some(color(hex)), "{role}");
    }
    assert_eq!(theme.markdown_color("link_underline").unwrap().alpha, 0);
}

#[test]
fn every_markdown_role_of_every_preset_reads_at_aa() {
    for preset in Theme::presets() {
        let theme = Theme::builtin(preset.id).unwrap();
        let ink = |role: &str| theme.markdown_color(role).unwrap();
        for role in core_config::MarkdownColors::roles() {
            let surface = match *role {
                "code_text" => theme.code_bg,
                "highlight_bg" | "quote_border" | "link_underline" => continue,
                _ => theme.bg_primary,
            };
            let ratio = ink(role).contrast_ratio(surface);
            assert!(ratio >= 4.5, "{}: {role} has {ratio}:1", preset.id);
        }
        let hl = ink("highlight_bg");
        let ratio = theme
            .text_normal
            .contrast_ratio(hl)
            .max(theme.bg_primary.contrast_ratio(hl));
        assert!(
            ratio >= 4.5,
            "{}: highlighted text has {ratio}:1",
            preset.id
        );
        // The quote rail is a graphic, so 3:1 is enough.
        let ratio = ink("quote_border").contrast_ratio(theme.bg_primary);
        assert!(ratio >= 3.0, "{}: quote rail has {ratio}:1", preset.id);
    }
}

#[test]
fn the_obsidian_presets_keep_their_neutral_roles() {
    for theme in [Theme::obsidian_dark(), Theme::obsidian_light()] {
        assert_eq!(theme.markdown, core_config::MarkdownColors::default());
        assert_eq!(theme.markdown_color("h1"), Some(theme.text_normal));
        assert_eq!(theme.markdown_color("h6"), Some(theme.text_muted));
        assert_eq!(theme.markdown_color("tag_text"), Some(theme.accent));
        assert_eq!(theme.markdown_color("link_underline"), Some(theme.link));
        assert_eq!(theme.markdown_color("made_up"), None);
    }
}

#[test]
fn a_theme_without_a_markdown_table_inherits_its_base_roles_without_warnings() {
    let loaded = load_theme(
        "base = \"gruvbox-material-dark-hard\"\n\n[colors]\ntext_faint = \"#ff0000\"\n",
        &Theme::obsidian_light(),
    )
    .expect("valid TOML");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(
        loaded.value.markdown,
        Theme::gruvbox_material_dark_hard().markdown
    );
    // A role that follows a token follows the theme's own value of it.
    assert_eq!(
        loaded.value.markdown_color("strike"),
        Some(color("#ff0000"))
    );
}

#[test]
fn markdown_roles_round_trip_and_write_only_what_differs() {
    let mut theme = Theme::gruvbox_material_dark_hard();
    *theme.markdown.get_mut("h1").unwrap() = Some(color("#ff8800"));
    *theme.markdown.get_mut("underline").unwrap() = Some(color("#89b482"));
    let source = theme.to_toml(Some("gruvbox-material-dark-hard"));
    assert!(source.contains("[markdown]"), "{source}");
    assert!(source.contains("h1 = \"#ff8800\""), "{source}");
    assert!(source.contains("underline = \"#89b482\""), "{source}");
    assert!(
        !source.contains("h2 ="),
        "unchanged roles are omitted: {source}"
    );
    let (loaded, base) =
        core_config::load_theme_with_base(&source, &Theme::obsidian_dark()).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value, theme);
    assert_eq!(base.as_deref(), Some("gruvbox-material-dark-hard"));

    // Without a base every role of its own is written.
    let source = theme.to_toml(None);
    let loaded = load_theme(&source, &Theme::obsidian_dark()).unwrap();
    assert_eq!(loaded.value, theme);
    // An unchanged Obsidian theme writes no markdown table at all.
    assert!(
        !Theme::obsidian_dark()
            .to_toml(Some("obsidian-dark"))
            .contains("markdown")
    );
}

#[test]
fn unknown_or_malformed_markdown_roles_are_warnings() {
    let fallback = Theme::obsidian_dark();
    let loaded = load_theme(
        "[markdown]\nh1 = \"nope\"\nh9 = \"#ffffff\"\nbold = 3\nh2 = \"#123456\"\n",
        &fallback,
    )
    .expect("valid TOML");
    assert_eq!(loaded.value.markdown.h1, None);
    assert_eq!(loaded.value.markdown.h2, Some(color("#123456")));
    for key in ["markdown.h1", "markdown.h9", "markdown.bold"] {
        assert!(
            loaded.warnings.iter().any(|warning| warning.key == key),
            "no warning for `{key}`"
        );
    }
}
