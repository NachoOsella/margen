use core_config::{ConfigError, KeySequence, Platform, Settings, edit};

#[test]
fn replaces_a_value_and_keeps_comments() {
    let source = "\
# Vault settings
# Written by hand.

[editor]
# Read comfortably on a laptop.
font_size = 16.0 # points
line_width = 700.0

[appearance]
mode = \"dark\" # keep it dark
";
    let edited = edit::set(source, &["editor", "font_size"], 18.0).expect("the edit applies");

    assert!(edited.contains("# Vault settings"));
    assert!(edited.contains("# Written by hand."));
    assert!(edited.contains("# Read comfortably on a laptop."));
    assert!(edited.contains("# points"));
    assert!(edited.contains("# keep it dark"));
    assert!(edited.contains("line_width = 700.0"));

    let loaded = Settings::parse(&edited, Platform::Other).expect("the edited file parses");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.editor.font_size, 18.0);
    assert_eq!(loaded.value.editor.line_width, 700.0);
    assert_eq!(loaded.value.appearance.mode, core_config::ThemeMode::Dark);
}

#[test]
fn adds_a_key_to_an_existing_table() {
    let source = "# mine\n\n[editor]\nfont_size = 16.0\n";
    let edited = edit::set(source, &["editor", "line_width"], 800.0).expect("the edit applies");

    assert!(edited.contains("# mine"));
    let loaded = Settings::parse(&edited, Platform::Other).expect("the edited file parses");
    assert_eq!(loaded.value.editor.font_size, 16.0);
    assert_eq!(loaded.value.editor.line_width, 800.0);
}

#[test]
fn creates_the_section_and_key_when_missing() {
    let edited =
        edit::set("# fresh vault\n", &["appearance", "mode"], "light").expect("the edit applies");

    assert!(edited.contains("# fresh vault"));
    let loaded = Settings::parse(&edited, Platform::Other).expect("the edited file parses");
    assert_eq!(loaded.value.appearance.mode, core_config::ThemeMode::Light);
    // The rest of the defaults survive because the loader fills them in.
    assert_eq!(
        loaded.value.editor.font_size,
        core_config::Editor::default().font_size
    );
}

#[test]
fn writes_arrays_of_strings() {
    let source = "[hotkeys]\n\"switcher:open\" = \"Mod+K\"\n";
    let edited = edit::set(
        source,
        &["hotkeys", "editor:demo"],
        vec!["Ctrl+K Ctrl+T".to_owned(), "Alt+D".to_owned()],
    )
    .expect("the edit applies");

    let loaded = Settings::parse(&edited, Platform::Other).expect("the edited file parses");
    assert_eq!(
        loaded.value.hotkeys.bindings_for("editor:demo"),
        [
            KeySequence::parse("Ctrl+K Ctrl+T").expect("valid"),
            KeySequence::parse("Alt+D").expect("valid"),
        ]
    );
    assert_eq!(
        loaded
            .value
            .hotkeys
            .bindings_for(core_config::commands::QUICK_SWITCHER),
        [KeySequence::parse("Mod+K").expect("valid")]
    );
}

#[test]
fn removes_a_key_so_the_default_applies_again() {
    let source = "# top\n\n[editor]\nfont_size = 18.0\nline_width = 800.0\n";
    let edited = edit::remove(source, &["editor", "font_size"]).expect("the edit applies");

    assert!(edited.contains("# top"));
    assert!(!edited.contains("font_size"));
    assert!(edited.contains("line_width"));

    let loaded = Settings::parse(&edited, Platform::Other).expect("the edited file parses");
    assert_eq!(
        loaded.value.editor.font_size,
        core_config::Editor::default().font_size
    );
    assert_eq!(loaded.value.editor.line_width, 800.0);
}

#[test]
fn removing_a_missing_key_changes_nothing() {
    let source = "[editor]\nfont_size = 18.0\n";
    let edited = edit::remove(source, &["editor", "missing"]).expect("the edit applies");
    assert_eq!(edited, source);
}

#[test]
fn rejects_a_path_through_a_value() {
    let source = "[editor]\nfont_size = 16.0\n";
    let error = edit::set(source, &["editor", "font_size", "point"], 1.0)
        .expect_err("a number is not a table");
    assert!(matches!(error, ConfigError::Edit(_)), "{error:?}");
    assert!(error.to_string().contains("editor.font_size"));
}

#[test]
fn rejects_an_empty_path() {
    assert!(matches!(edit::set("", &[], 1.0), Err(ConfigError::Edit(_))));
    assert!(matches!(edit::remove("", &[""]), Err(ConfigError::Edit(_))));
}

#[test]
fn rejects_text_that_is_not_toml() {
    assert!(matches!(
        edit::set("[editor\n", &["editor", "font_size"], 1.0),
        Err(ConfigError::Parse(_))
    ));
}

#[test]
fn removing_from_a_missing_section_changes_nothing() {
    let source = "[editor]\nfont_size = 18.0\n";
    let edited = edit::remove(source, &["brand_new", "key"]).expect("the edit applies");
    assert_eq!(edited, source);
}

#[test]
fn refuses_to_replace_a_section_with_a_value() {
    let source = "[editor]\nfont_size = 18.0\n";
    let error = edit::set(source, &["editor"], 1.0).expect_err("a section is not a setting");
    assert!(matches!(error, ConfigError::Edit(_)), "{error:?}");
    assert!(error.to_string().contains("editor"));
}

#[test]
fn edits_inside_an_inline_table() {
    let source = "editor = { font_size = 16.0, line_width = 700.0 } # inline\n";
    let edited = edit::set(source, &["editor", "font_size"], 18.0).expect("the edit applies");

    assert!(edited.contains("# inline"));
    let loaded = Settings::parse(&edited, Platform::Other).expect("the edited file parses");
    assert_eq!(loaded.value.editor.font_size, 18.0);
    assert_eq!(loaded.value.editor.line_width, 700.0);
}

#[test]
fn refuses_to_remove_a_section() {
    let table = "[editor]\nfont_size = 18.0\n";
    let error = edit::remove(table, &["editor"]).expect_err("a table is not a setting");
    assert!(matches!(error, ConfigError::Edit(_)), "{error:?}");
    assert!(error.to_string().contains("editor"));

    let inline = "editor = { font_size = 18.0 }\n";
    let error = edit::remove(inline, &["editor"]).expect_err("an inline table is not a setting");
    assert!(matches!(error, ConfigError::Edit(_)), "{error:?}");

    let arrays = "[[notes]]\nname = \"one\"\n";
    let error = edit::remove(arrays, &["notes"]).expect_err("an array of tables is not a setting");
    assert!(matches!(error, ConfigError::Edit(_)), "{error:?}");
}

#[test]
fn preserves_crlf_line_endings() {
    let source = "# top\r\n[editor]\r\nfont_size = 16.0\r\n";
    let edits = [
        edit::set(source, &["editor", "font_size"], 18.0).expect("replace"),
        edit::set(source, &["editor", "line_width"], 800.0).expect("add"),
        edit::set(source, &["appearance", "mode"], "light").expect("new section"),
        edit::remove(source, &["editor", "font_size"]).expect("remove"),
    ];
    for edited in edits {
        assert!(!edited.replace("\r\n", "").contains('\n'), "{edited:?}");
        assert!(edited.contains("\r\n"), "{edited:?}");
        Settings::parse(&edited, Platform::Other).expect("the edited file parses");
    }
}
