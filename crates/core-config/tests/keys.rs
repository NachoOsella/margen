use core_config::{
    Chord, ChordError, Key, KeySequence, Keybindings, Modifiers, Platform, Settings, WarningKind,
    commands,
};

fn other() -> Platform {
    Platform::Other
}

fn mac() -> Platform {
    Platform::MacOs
}

fn chord(input: &str) -> Chord {
    Chord::parse(input).unwrap_or_else(|error| panic!("`{input}`: {error}"))
}

fn sequence(input: &str) -> KeySequence {
    KeySequence::parse(input).unwrap_or_else(|error| panic!("`{input}`: {error}"))
}

#[test]
fn parses_and_displays_a_chord() {
    let ctrl_k = chord("Ctrl+K");
    assert_eq!(ctrl_k.key(), Key::Character('k'));
    assert!(ctrl_k.modifiers().control);
    assert!(!ctrl_k.modifiers().command);
    assert_eq!(ctrl_k.to_string(), "Ctrl+K");
}

#[test]
fn modifier_order_and_case_do_not_matter() {
    assert_eq!(chord("Shift+Ctrl+K"), chord("Ctrl+Shift+K"));
    assert_eq!(chord("ctrl+shift+k"), chord("Ctrl+Shift+K"));
    assert_eq!(chord("Shift+Ctrl+K").to_string(), "Ctrl+Shift+K");
}

#[test]
fn mod_stays_symbolic_in_the_chord() {
    let symbolic = chord("Mod+K");
    assert!(symbolic.modifiers().primary);
    assert!(!symbolic.modifiers().control);
    assert!(!symbolic.modifiers().command);
    assert_eq!(symbolic.to_string(), "Mod+K");
}

#[test]
fn resolves_mod_only_for_matching() {
    let symbolic = chord("Mod+K");
    let ctrl = chord("Ctrl+K");
    let cmd = chord("Cmd+K");

    assert!(symbolic.matches(&ctrl, other()));
    assert!(!symbolic.matches(&cmd, other()));
    assert!(symbolic.matches(&cmd, mac()));
    assert!(!symbolic.matches(&ctrl, mac()));

    assert_eq!(symbolic.resolved(other()).to_string(), "Ctrl+K");
    assert_eq!(symbolic.resolved(mac()).to_string(), "Cmd+K");
    // Resolving returns a copy; the stored chord stays symbolic.
    assert_eq!(symbolic.to_string(), "Mod+K");
}

#[test]
fn accepts_modifier_aliases() {
    for input in ["Cmd+K", "Command+K", "Super+K", "Meta+K", "Win+K"] {
        assert!(chord(input).modifiers().command, "`{input}`");
    }
    for input in ["Alt+K", "Option+K", "Opt+K"] {
        assert!(chord(input).modifiers().alt, "`{input}`");
    }
    assert!(chord("Control+K").modifiers().control);
    assert!(chord("Mod+K").modifiers().primary);
}

#[test]
fn parses_named_function_and_punctuation_keys() {
    let cases = [
        ("Tab", Key::Tab),
        ("esc", Key::Escape),
        ("Return", Key::Enter),
        ("space", Key::Space),
        ("del", Key::Delete),
        ("pgdn", Key::PageDown),
        ("arrowleft", Key::ArrowLeft),
        ("F5", Key::Function(5)),
        ("f24", Key::Function(24)),
        ("\\", Key::Character('\\')),
        (",", Key::Character(',')),
    ];
    for (input, expected) in cases {
        assert_eq!(chord(input).key(), expected, "`{input}`");
    }
    assert_eq!(chord("f5").to_string(), "F5");
    assert_eq!(chord("arrowleft").to_string(), "Left");
}

#[test]
fn lowercases_letters_with_unicode_rules() {
    assert_eq!(chord("Ñ").key(), Key::Character('ñ'));
    assert_eq!(chord("ñ"), chord("Ñ"));
    assert_eq!(chord("ñ").to_string(), "Ñ");
    assert_eq!(chord("é"), chord("É"));
    assert_eq!(chord("Mod+ñ"), chord("Mod+Ñ"));
}

#[test]
fn parses_a_plus_key() {
    let ctrl_plus = chord("Ctrl++");
    assert_eq!(ctrl_plus.key(), Key::Character('+'));
    assert!(ctrl_plus.modifiers().control);
    assert_eq!(ctrl_plus.to_string(), "Ctrl++");
    assert_eq!(chord("Ctrl++"), ctrl_plus);
    assert_eq!(chord("+").key(), Key::Character('+'));
    assert_eq!(chord("+").to_string(), "+");
}

#[test]
fn rejects_empty_modifiers_and_malformed_chords() {
    assert_eq!(Chord::parse(""), Err(ChordError::Empty));
    assert_eq!(Chord::parse("   "), Err(ChordError::Empty));
    assert_eq!(Chord::parse("Ctrl+"), Err(ChordError::MissingKey));
    assert_eq!(Chord::parse("+K"), Err(ChordError::EmptyToken));
    assert_eq!(Chord::parse("++"), Err(ChordError::EmptyToken));
    assert_eq!(Chord::parse("Ctrl++K"), Err(ChordError::EmptyToken));
    assert_eq!(Chord::parse("++K"), Err(ChordError::EmptyToken));
    assert_eq!(
        Chord::parse("Hyper+K"),
        Err(ChordError::UnknownToken("Hyper".to_owned()))
    );
    assert_eq!(
        Chord::parse("Ctrl+Nope"),
        Err(ChordError::UnknownToken("Nope".to_owned()))
    );
    assert_eq!(
        Chord::parse("Ctrl+F25"),
        Err(ChordError::UnknownToken("F25".to_owned()))
    );
    assert_eq!(KeySequence::parse("   "), Err(ChordError::Empty));
}

#[test]
fn rejects_control_characters() {
    assert_eq!(
        Chord::parse("Ctrl+\u{7}"),
        Err(ChordError::ControlCharacter)
    );
    assert_eq!(
        Chord::parse("Ctrl+\u{0}K"),
        Err(ChordError::ControlCharacter)
    );
    assert_eq!(
        KeySequence::parse("Ctrl+K\tCtrl+T"),
        Err(ChordError::ControlCharacter)
    );
    // Whitespace around the hotkey is trimmed, not rejected.
    assert_eq!(KeySequence::parse(" Ctrl+K \n"), Ok(sequence("Ctrl+K")));
}

#[test]
fn parses_hotkey_sequences() {
    let hotkey = sequence("Ctrl+K Ctrl+T");
    assert_eq!(hotkey.chords().len(), 2);
    assert_eq!(hotkey.chords()[0], chord("Ctrl+K"));
    assert_eq!(hotkey.chords()[1], chord("Ctrl+T"));
    assert_eq!(hotkey.to_string(), "Ctrl+K Ctrl+T");
    assert_eq!(sequence("Ctrl+K Ctrl+T"), hotkey);
    assert_eq!(
        KeySequence::new(vec![chord("Ctrl+K"), chord("Ctrl+T")]),
        Some(hotkey)
    );
    assert_eq!(KeySequence::new(Vec::new()), None);
}

#[test]
fn matches_sequences_and_prefixes_with_the_platform() {
    let symbolic = sequence("Mod+K Ctrl+T");
    assert!(symbolic.matches(&sequence("Ctrl+K Ctrl+T"), other()));
    assert!(!symbolic.matches(&sequence("Cmd+K Ctrl+T"), other()));
    assert!(symbolic.matches(&sequence("Cmd+K Ctrl+T"), mac()));

    let prefix = sequence("Mod+K");
    assert!(symbolic.starts_with(&prefix, other()));
    assert!(symbolic.starts_with(&prefix, mac()));
    assert!(!prefix.starts_with(&symbolic, other()));
    assert!(!sequence("Ctrl+K A").starts_with(&sequence("Ctrl+K B"), other()));
}

#[test]
fn finds_exact_and_prefix_conflicts() {
    let mut bindings = Keybindings::new();
    bindings.bind("a:one", vec![sequence("Ctrl+K")]);
    bindings.bind("b:two", vec![sequence("Ctrl+K")]);
    let conflicts = bindings.conflicts(other());
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].sequence, sequence("Ctrl+K"));
    assert_eq!(conflicts[0].command, "a:one");
    assert_eq!(conflicts[0].other, "b:two");
    assert_eq!(conflicts[0].longer, None);
    assert_eq!(conflicts[0].warning().kind, WarningKind::Conflict);

    let mut bindings = Keybindings::new();
    bindings.bind("a:one", vec![sequence("Mod+K")]);
    bindings.bind("b:two", vec![sequence("Ctrl+K Ctrl+T")]);
    let conflicts = bindings.conflicts(other());
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].sequence, sequence("Ctrl+K"));
    assert_eq!(conflicts[0].command, "a:one");
    assert_eq!(conflicts[0].other, "b:two");
    assert_eq!(conflicts[0].longer, Some(sequence("Ctrl+K Ctrl+T")));

    // The same bindings on macOS are Mod+K (Cmd+K) against Ctrl+K, which do not overlap.
    assert!(bindings.conflicts(mac()).is_empty());
}

#[test]
fn sequences_that_share_a_first_chord_but_diverge_do_not_conflict() {
    let mut bindings = Keybindings::new();
    bindings.bind("a:one", vec![sequence("Ctrl+K A")]);
    bindings.bind("b:two", vec![sequence("Ctrl+K B")]);
    assert!(bindings.conflicts(other()).is_empty());
}

#[test]
fn a_command_bound_twice_is_not_a_cross_command_conflict() {
    let mut bindings = Keybindings::new();
    bindings.bind("a:one", vec![sequence("Ctrl+K"), sequence("Ctrl+K")]);
    bindings.bind("b:two", vec![sequence("Ctrl+K Ctrl+T")]);
    // The duplicate inside `a:one` is reported once against `b:two`.
    let conflicts = bindings.conflicts(other());
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].longer, Some(sequence("Ctrl+K Ctrl+T")));

    let mut alone = Keybindings::new();
    alone.bind("a:one", vec![sequence("Ctrl+K"), sequence("Ctrl+K")]);
    assert!(alone.conflicts(other()).is_empty());
}

#[test]
fn custom_hotkeys_replace_defaults_and_report_conflicts() {
    let loaded = Settings::parse(
        r#"
[hotkeys]
"switcher:open" = "Mod+Shift+K"
"custom:cmd" = "Mod+Shift+K"
"editor:demo" = "Ctrl+J Ctrl+T"
"#,
        other(),
    )
    .expect("valid TOML");

    let settings = loaded.value;
    assert_eq!(
        settings.hotkeys.bindings_for(commands::QUICK_SWITCHER),
        [sequence("Mod+Shift+K")]
    );
    assert_eq!(
        settings.hotkeys.bindings_for("editor:demo"),
        [sequence("Ctrl+J Ctrl+T")]
    );

    let conflicts = settings.hotkeys.conflicts(other());
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].command, "custom:cmd");
    assert_eq!(conflicts[0].other, commands::QUICK_SWITCHER);
    assert!(
        loaded
            .warnings
            .iter()
            .any(|warning| warning.kind == WarningKind::Conflict
                && warning.detail.contains("custom:cmd")),
        "{:?}",
        loaded.warnings
    );
}

#[test]
fn a_malformed_hotkey_keeps_the_default() {
    let loaded = Settings::parse(
        r#"
[hotkeys]
"switcher:open" = "Ctrl+Nope"
"settings:open" = "Mod+,"
"editor:demo" = ["Ctrl+K", 7]
"#,
        other(),
    )
    .expect("valid TOML");

    assert_eq!(
        loaded.value.hotkeys.bindings_for(commands::QUICK_SWITCHER),
        [sequence("Mod+O")]
    );
    assert_eq!(
        loaded.value.hotkeys.bindings_for("settings:open"),
        [sequence("Mod+,")]
    );
    assert!(loaded.value.hotkeys.bindings_for("editor:demo").is_empty());

    for key in ["hotkeys.switcher:open", "hotkeys.editor:demo"] {
        assert!(
            loaded
                .warnings
                .iter()
                .any(|warning| { warning.kind == WarningKind::InvalidValue && warning.key == key }),
            "no warning for `{key}` in {:?}",
            loaded.warnings
        );
    }
}

#[test]
fn iterates_commands_sorted_by_id() {
    let bindings = Keybindings::defaults();
    let ids: Vec<&str> = bindings.iter().map(|(command, _)| command).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted);
    assert_eq!(bindings.len(), 22);
    assert!(!bindings.is_empty());
}

#[test]
fn unbinds_a_command() {
    let mut bindings = Keybindings::defaults();
    let removed = bindings
        .unbind(commands::SETTINGS)
        .expect("a default binding");
    assert_eq!(removed.len(), 1);
    assert!(bindings.bindings_for(commands::SETTINGS).is_empty());
    assert!(bindings.unbind("missing:command").is_none());
}

#[test]
fn builds_a_chord_from_its_parts() {
    let built = Chord::new(
        Key::Character('k'),
        Modifiers {
            control: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(built, chord("Ctrl+K"));
    assert_eq!(built.to_string(), "Ctrl+K");
}

#[test]
fn folds_only_characters_that_round_trip() {
    assert_eq!(Key::character('K'), Key::Character('k'));
    assert_eq!(Key::character('Ñ'), Key::Character('ñ'));
    assert_eq!(Key::character('k'), Key::Character('k'));
    // `ı` uppercases to `I`, which lowercases to `i`: folding would not survive a save.
    assert_eq!(Key::character('ı'), Key::Character('ı'));
    // `İ` lowercases to two characters, so it keeps its form.
    assert_eq!(Key::character('İ'), Key::Character('İ'));
    assert_eq!(Key::character('5'), Key::Character('5'));
}

#[test]
fn event_chords_normalize_their_key() {
    let parsed = chord("Ctrl+K");
    let event = Chord::new(
        Key::Character('K'),
        Modifiers {
            control: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(event, parsed);
    assert!(event.matches(&parsed, other()));
    assert!(event.matches(&parsed, mac()));

    let event = Chord::new(
        Key::Character('ı'),
        Modifiers {
            primary: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(event, chord("Mod+ı"));
    assert_eq!(event.to_string(), "Mod+ı");
}

#[test]
fn display_round_trips_every_printed_chord() {
    for input in [
        "Mod+ı",
        "Mod+İ",
        "Mod+ß",
        "Mod+ẞ",
        "Ctrl+Ñ",
        "Alt+ǅ",
        "Ctrl+K",
        "Ctrl++",
        "F5",
        "PgDn",
        "Mod+Alt+Left",
        "Ctrl+,",
    ] {
        let parsed = chord(input);
        let printed = parsed.to_string();
        let reparsed = Chord::parse(&printed)
            .unwrap_or_else(|error| panic!("`{printed}` from `{input}`: {error}"));
        assert_eq!(reparsed, parsed, "`{input}` printed as `{printed}`");
    }
}

#[test]
fn dotless_i_survives_a_settings_round_trip() {
    let hotkey = sequence("Mod+ı");
    let mut settings = Settings::default();
    settings.hotkeys.bind("editor:demo", vec![hotkey.clone()]);

    let text = settings.to_toml().expect("settings serialize");
    assert!(text.contains("Mod+ı"), "{text}");

    let loaded = Settings::parse(&text, other()).expect("written settings parse");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.hotkeys.bindings_for("editor:demo"), [hotkey]);
}
