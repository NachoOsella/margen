use core_config::{
    ConfigError, KeySequence, LinkFormat, NewNoteLocation, Platform, Settings, ThemeMode, ViewMode,
    Warning, WarningKind, commands,
};

fn load(source: &str) -> core_config::Loaded<Settings> {
    Settings::parse(source, Platform::Other).expect("valid TOML")
}

fn warning<'a>(warnings: &'a [Warning], key: &str) -> &'a Warning {
    warnings
        .iter()
        .find(|warning| warning.key == key)
        .unwrap_or_else(|| panic!("no warning for `{key}` in {warnings:?}"))
}

fn hotkey(settings: &Settings, command: &str) -> KeySequence {
    let bindings = settings.hotkeys.bindings_for(command);
    assert_eq!(
        bindings.len(),
        1,
        "`{command}` should have one default hotkey"
    );
    bindings[0].clone()
}

#[test]
fn reads_defaults_from_an_empty_file() {
    let loaded = load("");
    assert!(loaded.warnings.is_empty());
    let settings = loaded.value;
    assert_eq!(settings, Settings::default());

    assert_eq!(settings.editor.font_size, 17.0);
    assert_eq!(settings.editor.line_height, 1.6);
    assert_eq!(settings.editor.line_width, 760.0);
    assert!(settings.editor.readable_line_length);
    assert_eq!(settings.editor.view_mode, ViewMode::Live);

    assert!(settings.daily_notes.folder.is_empty());
    assert_eq!(settings.daily_notes.date_format, "YYYY-MM-DD");
    assert!(settings.daily_notes.template.is_empty());

    assert!(settings.files.attachment_folder.is_empty());
    assert_eq!(settings.files.new_note_location, NewNoteLocation::Root);
    assert_eq!(settings.files.link_format, LinkFormat::Wikilink);

    assert_eq!(settings.appearance.theme, "obsidian-dark");
    assert_eq!(settings.appearance.mode, ThemeMode::Dark);
    assert_eq!(settings.appearance.ui_font_size, 14.0);
    assert_eq!(settings.appearance.code_font_size, 14.5);
}

#[test]
fn ships_obsidians_default_hotkeys() {
    let settings = Settings::default();
    let expected = [
        (commands::QUICK_SWITCHER, "Mod+O"),
        (commands::COMMAND_PALETTE, "Mod+P"),
        (commands::NEW_NOTE, "Mod+N"),
        (commands::TOGGLE_READING_VIEW, "Mod+E"),
        (commands::SEARCH, "Mod+Shift+F"),
        (commands::CLOSE_TAB, "Mod+W"),
        (commands::NEXT_TAB, "Ctrl+Tab"),
        (commands::BACK, "Mod+Alt+Left"),
        (commands::FORWARD, "Mod+Alt+Right"),
        (commands::SETTINGS, "Mod+,"),
        (commands::FIND, "Mod+F"),
        (commands::REPLACE, "Mod+H"),
    ];
    for (command, sequence) in expected {
        assert_eq!(
            hotkey(&settings, command),
            KeySequence::parse(sequence).expect("a default hotkey parses"),
            "`{command}`"
        );
    }
    // Split right exists as a command but ships without a hotkey, as in Obsidian.
    assert!(
        settings
            .hotkeys
            .bindings_for(commands::SPLIT_RIGHT)
            .is_empty()
    );
    assert!(settings.hotkeys.conflicts(Platform::Other).is_empty());
    assert!(settings.hotkeys.conflicts(Platform::MacOs).is_empty());
}

#[test]
fn overrides_only_what_the_file_names() {
    let loaded = load(
        r##"
[editor]
font_size = 18
view_mode = "reading"
readable_line_length = false

[daily_notes]
folder = "Journal"
date_format = "DD.MM.YYYY"
template = "Templates/Daily.md"

[files]
attachment_folder = "assets"
new_note_location = "folder"
new_note_folder = "Notes"
link_format = "markdown"

[appearance]
theme = "nord"
mode = "light"
ui_font = "Inter"
text_font = "Source Serif"
code_font = "JetBrains Mono"
ui_font_size = 14
code_font_size = 12.5

[hotkeys]
"switcher:open" = "Mod+Shift+K"
"workspace:next-tab" = []
"editor:demo" = ["Ctrl+J Ctrl+T", "Alt+D"]
"##,
    );

    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let settings = loaded.value;

    assert_eq!(settings.editor.font_size, 18.0);
    assert_eq!(settings.editor.view_mode, ViewMode::Reading);
    assert!(!settings.editor.readable_line_length);
    // Untouched keys keep their defaults.
    assert_eq!(settings.editor.line_width, 760.0);
    assert_eq!(settings.editor.line_height, 1.6);

    assert_eq!(settings.daily_notes.folder, "Journal");
    assert_eq!(settings.daily_notes.date_format, "DD.MM.YYYY");
    assert_eq!(settings.daily_notes.template, "Templates/Daily.md");

    assert_eq!(settings.files.attachment_folder, "assets");
    assert_eq!(settings.files.new_note_location, NewNoteLocation::Folder);
    assert_eq!(settings.files.new_note_folder, "Notes");
    assert_eq!(settings.files.link_format, LinkFormat::Markdown);

    assert_eq!(settings.appearance.theme, "nord");
    assert_eq!(settings.appearance.mode, ThemeMode::Light);
    assert_eq!(settings.appearance.ui_font, "Inter");
    assert_eq!(settings.appearance.text_font, "Source Serif");
    assert_eq!(settings.appearance.code_font, "JetBrains Mono");
    assert_eq!(settings.appearance.ui_font_size, 14.0);
    assert_eq!(settings.appearance.code_font_size, 12.5);

    assert_eq!(
        settings.hotkeys.bindings_for(commands::QUICK_SWITCHER),
        [KeySequence::parse("Mod+Shift+K").expect("a valid hotkey")]
    );
    assert!(settings.hotkeys.bindings_for(commands::NEXT_TAB).is_empty());
    let demo: Vec<String> = settings
        .hotkeys
        .bindings_for("editor:demo")
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(demo, ["Ctrl+J Ctrl+T", "Alt+D"]);
    // Commands the file does not mention keep their default.
    assert_eq!(
        settings.hotkeys.bindings_for(commands::COMMAND_PALETTE),
        [KeySequence::parse("Mod+P").expect("a valid hotkey")]
    );
}

#[test]
fn invalid_values_fall_back_to_defaults_with_a_warning() {
    let loaded = load(
        r#"
[editor]
font_size = "big"
line_height = 0
line_width = -3

[appearance]
mode = "sepia"

[files]
link_format = "html"

[hotkeys]
"switcher:open" = 3
"editor:demo" = ["Ctrl+K", 7]
"#,
    );

    let settings = &loaded.value;
    assert_eq!(settings.editor.font_size, 17.0);
    assert_eq!(settings.editor.line_height, 1.6);
    assert_eq!(settings.editor.line_width, 760.0);
    assert_eq!(settings.appearance.mode, ThemeMode::Dark);
    assert_eq!(settings.files.link_format, LinkFormat::Wikilink);
    assert_eq!(
        settings.hotkeys.bindings_for(commands::QUICK_SWITCHER),
        [KeySequence::parse("Mod+O").expect("a valid hotkey")]
    );
    assert!(settings.hotkeys.bindings_for("editor:demo").is_empty());

    for key in [
        "editor.font_size",
        "editor.line_height",
        "editor.line_width",
        "appearance.mode",
        "files.link_format",
        "hotkeys.switcher:open",
        "hotkeys.editor:demo",
    ] {
        assert_eq!(
            warning(&loaded.warnings, key).kind,
            WarningKind::InvalidValue,
            "`{key}`"
        );
    }
}

#[test]
fn unknown_keys_warn_and_still_load() {
    let loaded = load(
        r#"
plugins = true

[editor]
fontsize = 12

[appearance]
modee = "dark"

[unknown_section]
anything = 1
"#,
    );

    let keys: Vec<&str> = loaded
        .warnings
        .iter()
        .map(|warning| warning.key.as_str())
        .collect();
    for key in [
        "plugins",
        "editor.fontsize",
        "appearance.modee",
        "unknown_section",
    ] {
        assert!(
            keys.contains(&key),
            "missing unknown key `{key}` in {keys:?}"
        );
        assert_eq!(warning(&loaded.warnings, key).kind, WarningKind::UnknownKey);
    }
    assert_eq!(loaded.value.editor.font_size, 17.0);
    assert_eq!(loaded.value.appearance.mode, ThemeMode::Dark);
}

#[test]
fn a_section_of_the_wrong_type_falls_back_to_defaults() {
    let loaded = load(
        r#"
editor = "small"

[appearance]
mode = "light"
"#,
    );

    assert_eq!(loaded.value.editor, core_config::Editor::default());
    assert_eq!(loaded.value.appearance.mode, ThemeMode::Light);
    assert_eq!(
        warning(&loaded.warnings, "editor").kind,
        WarningKind::InvalidValue
    );
    assert!(
        warning(&loaded.warnings, "editor")
            .detail
            .contains("expected a table")
    );
}

#[test]
fn a_prefix_hotkey_conflict_is_reported() {
    let loaded = load(
        r#"
[hotkeys]
"editor:demo" = "Mod+O Mod+P"
"#,
    );

    let conflicts = loaded.value.hotkeys.conflicts(Platform::Other);
    assert_eq!(conflicts.len(), 1, "{:?}", conflicts);
    assert_eq!(conflicts[0].command, commands::QUICK_SWITCHER);
    assert_eq!(conflicts[0].other, "editor:demo");
    assert_eq!(
        conflicts[0].longer,
        Some(
            KeySequence::parse("Mod+O Mod+P")
                .expect("a valid hotkey")
                .resolved(Platform::Other)
        )
    );
    assert!(
        loaded
            .warnings
            .iter()
            .any(|warning| warning.kind == WarningKind::Conflict
                && warning.detail.contains("editor:demo")),
        "{:?}",
        loaded.warnings
    );
}

#[test]
fn text_that_is_not_toml_is_an_error() {
    assert!(matches!(
        Settings::parse("[editor\nfont_size = 16", Platform::Other),
        Err(ConfigError::Parse(_))
    ));
}

#[test]
fn settings_round_trip_through_toml() {
    let mut settings = Settings::default();
    settings.editor.font_size = 18.0;
    settings.editor.view_mode = ViewMode::Source;
    settings.appearance.mode = ThemeMode::Light;
    settings.files.link_format = LinkFormat::Markdown;
    settings.daily_notes.folder = "Journal".to_owned();
    settings.hotkeys.bind(
        "editor:demo",
        vec![KeySequence::parse("Ctrl+J Ctrl+T").expect("valid")],
    );
    settings.hotkeys.bind(commands::NEXT_TAB, Vec::new());

    let text = settings.to_toml().expect("settings serialize");
    // `Mod` stays symbolic so the file works on every platform.
    assert!(text.contains("\"switcher:open\" = \"Mod+O\""));
    assert!(text.contains("\"app:go-back\" = \"Mod+Alt+Left\""));
    assert!(!text.contains("Ctrl+O"));
    assert!(text.contains("\"workspace:next-tab\" = []"));
    assert!(text.contains("\"editor:demo\" = \"Ctrl+J Ctrl+T\""));

    let loaded = load(&text);
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value, settings);

    // The same file parses unchanged for macOS; only conflict resolution would differ.
    let on_mac = Settings::parse(&text, Platform::MacOs).expect("the written settings parse");
    assert!(on_mac.warnings.is_empty(), "{:?}", on_mac.warnings);
    assert_eq!(on_mac.value, settings);
}

#[test]
fn resolves_the_built_in_palette_from_the_mode() {
    let mut appearance = Settings::default().appearance;

    assert!(appearance.is_dark(true));
    assert_eq!(
        appearance.builtin_theme(false),
        core_config::Theme::obsidian_dark()
    );

    appearance.mode = ThemeMode::Light;
    assert!(!appearance.is_dark(true));
    assert_eq!(
        appearance.builtin_theme(true),
        core_config::Theme::obsidian_light()
    );

    appearance.mode = ThemeMode::System;
    assert!(appearance.is_dark(true));
    assert!(!appearance.is_dark(false));
    assert_eq!(
        appearance.builtin_theme(false),
        core_config::Theme::obsidian_light()
    );
}

#[test]
fn names_a_custom_theme_only_when_it_is_not_built_in() {
    let mut appearance = Settings::default().appearance;
    assert_eq!(appearance.custom_theme(), None);

    appearance.theme = "obsidian-light".to_owned();
    assert_eq!(appearance.custom_theme(), None);

    appearance.theme = String::new();
    assert_eq!(appearance.custom_theme(), None);

    appearance.theme = "nord".to_owned();
    assert_eq!(appearance.custom_theme(), Some("nord"));
}

#[test]
fn accepts_integers_where_a_float_is_expected() {
    let loaded = load(
        r#"
[editor]
font_size = 18
line_width = 800

[appearance]
ui_font_size = 14
"#,
    );
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.editor.font_size, 18.0);
    assert_eq!(loaded.value.editor.line_width, 800.0);
    assert_eq!(loaded.value.appearance.ui_font_size, 14.0);
}

#[test]
fn the_language_defaults_to_auto_and_reads_an_override() {
    use core_config::Language;

    let defaults = Settings::default();
    assert_eq!(defaults.general.language, Language::Auto);
    let loaded = Settings::parse("[general]\nlanguage = \"es\"\n", Platform::Other).unwrap();
    assert_eq!(loaded.value.general.language, Language::Es);
    assert!(!loaded.has_warnings());
    let invalid = Settings::parse("[general]\nlanguage = \"xx\"\n", Platform::Other).unwrap();
    assert_eq!(invalid.value.general.language, Language::Auto);
    assert!(invalid.has_warnings());
}
