use core_config::{
    Platform, Settings, VIM_MAX_ESCAPE_TIMEOUT_MS, VIM_MAX_HALF_PAGE_RATIO,
    VIM_MAX_SCROLL_STEP_LINES, VIM_MIN_ESCAPE_TIMEOUT_MS, VIM_MIN_HALF_PAGE_RATIO,
    VIM_MIN_SCROLL_STEP_LINES, WarningKind, commands, edit,
};

#[test]
fn vim_defaults_are_opt_in_and_round_trip() {
    let loaded = Settings::parse("", Platform::Other).unwrap();
    assert!(!loaded.has_warnings());
    let vim = &loaded.value.vim;
    assert!(!vim.enabled && !vim.start_in_insert_mode);
    assert!(vim.editor_motions && vim.reading_motions && vim.navigation_motions);
    assert!(vim.use_system_clipboard && vim.show_mode_indicator);
    assert!(vim.escape_sequence.is_empty());
    assert_eq!(vim.escape_timeout_ms, 300);
    assert_eq!(vim.scroll_step_lines, 3);
    assert_eq!(vim.scroll_half_page_ratio, 0.5);
    assert!(
        loaded
            .value
            .hotkeys
            .bindings_for(commands::TOGGLE_VIM)
            .is_empty()
    );
    let written = loaded.value.to_toml().unwrap();
    assert!(!written.contains("[vim.normal]"));
    let round_trip = Settings::parse(&written, Platform::Other).unwrap();
    assert_eq!(round_trip.value, loaded.value);
    assert!(!round_trip.has_warnings(), "{:?}", round_trip.warnings);
}

#[test]
fn vim_warns_and_clamps_invalid_options() {
    let loaded = Settings::parse(
        r#"
[vim]
escape_sequence = "jñ"
escape_timeout_ms = -10
scroll_step_lines = 10000000000
scroll_half_page_ratio = nan
unknown = true
[vim.normal]
"" = "^"
"H" = "^"
"L" = 78
"gg" = ""
"#,
        Platform::Other,
    )
    .unwrap();
    let vim = &loaded.value.vim;
    assert!(vim.escape_sequence.is_empty());
    assert_eq!(vim.escape_timeout_ms, VIM_MIN_ESCAPE_TIMEOUT_MS);
    assert_eq!(vim.scroll_step_lines, VIM_MAX_SCROLL_STEP_LINES);
    assert_eq!(vim.scroll_half_page_ratio, 0.5);
    assert_eq!(vim.normal.len(), 2);
    assert_eq!(vim.normal["H"], "^");
    assert_eq!(vim.normal["gg"], "");
    for key in [
        "vim.escape_sequence",
        "vim.escape_timeout_ms",
        "vim.scroll_step_lines",
        "vim.scroll_half_page_ratio",
        "vim.normal.",
        "vim.normal.L",
    ] {
        assert!(
            loaded
                .warnings
                .iter()
                .any(|warning| warning.key == key && warning.kind == WarningKind::InvalidValue),
            "missing warning for {key}: {:?}",
            loaded.warnings
        );
    }
    assert!(
        loaded
            .warnings
            .iter()
            .any(|warning| warning.key == "vim.unknown" && warning.kind == WarningKind::UnknownKey)
    );

    for (sequence, valid) in [
        ("jj", true),
        ("jk", true),
        ("", true),
        ("j ", false),
        ("abc", false),
        ("j", false),
    ] {
        let parsed = Settings::parse(
            &format!("[vim]\nescape_sequence = {sequence:?}"),
            Platform::Other,
        )
        .unwrap();
        assert_eq!(
            parsed.value.vim.escape_sequence,
            if valid { sequence } else { "" }
        );
        assert_eq!(parsed.has_warnings(), !valid);
    }
    for (ratio, expected) in [
        (0.01, VIM_MIN_HALF_PAGE_RATIO),
        (3.0, VIM_MAX_HALF_PAGE_RATIO),
    ] {
        let loaded = Settings::parse(&format!("[vim]\nescape_timeout_ms = 3000\nscroll_step_lines = -2\nscroll_half_page_ratio = {ratio}"), Platform::Other).unwrap();
        assert_eq!(
            loaded.value.vim.escape_timeout_ms,
            VIM_MAX_ESCAPE_TIMEOUT_MS
        );
        assert_eq!(
            loaded.value.vim.scroll_step_lines,
            VIM_MIN_SCROLL_STEP_LINES
        );
        assert_eq!(loaded.value.vim.scroll_half_page_ratio, expected);
        assert_eq!(loaded.warnings.len(), 3);
    }
}

#[test]
fn vim_options_and_subtables_round_trip_and_allow_single_setting_edits() {
    let source = r#"# Retain my comment.
[vim]
enabled = false # opt in later
editor_motions = false
reading_motions = false
navigation_motions = false
start_in_insert_mode = true
use_system_clipboard = false
escape_sequence = "jk"
escape_timeout_ms = 450
scroll_step_lines = 5
scroll_half_page_ratio = 0.75
show_mode_indicator = false

[vim.visual]
"H" = "^"
[vim.insert]
"jj" = "<Esc>"
[vim.reading]
"<C-d>" = "half_page_down"
[vim.navigation]
"<C-w>l" = "focus_note"
"#;
    let edited = edit::set(source, &["vim", "enabled"], true).unwrap();
    let edited = edit::set(&edited, &["vim", "normal", "H"], "^").unwrap();
    assert!(edited.contains("enabled = true # opt in later"));
    assert!(edited.starts_with("# Retain my comment."));
    let loaded = Settings::parse(&edited, Platform::Other).unwrap();
    assert!(!loaded.has_warnings(), "{:?}", loaded.warnings);
    let vim = &loaded.value.vim;
    assert!(vim.enabled && vim.start_in_insert_mode);
    assert!(!vim.editor_motions && !vim.reading_motions && !vim.navigation_motions);
    assert!(!vim.use_system_clipboard && !vim.show_mode_indicator);
    assert_eq!(vim.escape_sequence, "jk");
    assert_eq!(vim.escape_timeout_ms, 450);
    assert_eq!(vim.scroll_step_lines, 5);
    assert_eq!(vim.scroll_half_page_ratio, 0.75);
    assert_eq!(vim.normal["H"], "^");
    assert_eq!(vim.visual["H"], "^");
    assert_eq!(vim.insert["jj"], "<Esc>");
    assert_eq!(vim.reading["<C-d>"], "half_page_down");
    assert_eq!(vim.navigation["<C-w>l"], "focus_note");

    let round_trip = Settings::parse(&loaded.value.to_toml().unwrap(), Platform::Other).unwrap();
    assert_eq!(round_trip.value, loaded.value);
    assert!(!round_trip.has_warnings(), "{:?}", round_trip.warnings);
    let removed = edit::remove(&edited, &["vim", "normal", "H"]).unwrap();
    let removed = edit::remove(&removed, &["vim", "enabled"]).unwrap();
    let reloaded = Settings::parse(&removed, Platform::Other).unwrap();
    assert!(!reloaded.has_warnings());
    assert!(!reloaded.value.vim.enabled);
    assert!(reloaded.value.vim.normal.is_empty());
    assert_eq!(reloaded.value.vim.visual, vim.visual);
}
