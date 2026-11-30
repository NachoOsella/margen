use core_config::{
    Chord, ChordError, Key, KeySequence, Keybindings, Platform, Settings, WarningKind, commands,
};

fn other() -> Platform {
    Platform::Other
}

fn mac() -> Platform {
    Platform::MacOs
}

fn chord(input: &str, platform: Platform) -> Chord {
    Chord::parse_with(input, platform).unwrap_or_else(|error| panic!("`{input}`: {error}"))
}

#[test]
fn parses_and_displays_a_chord() {
    let ctrl_k = chord("Ctrl+K", other());
    assert_eq!(ctrl_k.key(), Key::Character('k'));
    assert!(ctrl_k.modifiers().control);
    assert!(!ctrl_k.modifiers().command);
    assert_eq!(ctrl_k.to_string(), "Ctrl+K");
}

#[test]
fn modifier_order_and_case_do_not_matter() {
    assert_eq!(
        chord("Shift+Ctrl+K", other()),
        chord("Ctrl+Shift+K", other())
    );
    assert_eq!(
        chord("ctrl+shift+k", other()),
        chord("Ctrl+Shift+K", other())
    );
    assert_eq!(chord("Shift+Ctrl+K", other()).to_string(), "Ctrl+Shift+K");
}

#[test]
fn mod_is_control_off_macos_and_command_on_macos() {
    assert_eq!(chord("Mod+K", other()), chord("Ctrl+K", other()));
    assert_eq!(chord("Mod+K", other()).to_string(), "Ctrl+K");

    assert_eq!(chord("Mod+K", mac()), chord("Cmd+K", mac()));
    assert_eq!(chord("Mod+K", mac()).to_string(), "Cmd+K");
    // A literal Control chord stays Control on macOS.
    assert_eq!(chord("Ctrl+K", mac()).to_string(), "Ctrl+K");
    assert_ne!(chord("Mod+K", mac()), chord("Ctrl+K", mac()));
}

#[test]
fn accepts_modifier_aliases() {
    for input in ["Cmd+K", "Command+K", "Super+K", "Meta+K", "Win+K"] {
        assert!(chord(input, other()).modifiers().command, "`{input}`");
    }
    for input in ["Alt+K", "Option+K", "Opt+K"] {
        assert!(chord(input, other()).modifiers().alt, "`{input}`");
    }
    assert!(chord("Control+K", other()).modifiers().control);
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
        assert_eq!(chord(input, other()).key(), expected, "`{input}`");
    }
    assert_eq!(chord("f5", other()).to_string(), "F5");
    assert_eq!(chord("arrowleft", other()).to_string(), "Left");
}

#[test]
fn parses_a_plus_key() {
    let ctrl_plus = chord("Ctrl++", other());
    assert_eq!(ctrl_plus.key(), Key::Character('+'));
    assert!(ctrl_plus.modifiers().control);
    assert_eq!(ctrl_plus.to_string(), "Ctrl++");
    assert_eq!(chord("Ctrl++", other()), ctrl_plus);
    assert_eq!(chord("+", other()).key(), Key::Character('+'));
}

#[test]
fn parses_hotkey_sequences() {
    let sequence = KeySequence::parse_with("Ctrl+K Ctrl+T", other()).expect("a valid sequence");
    assert_eq!(sequence.chords().len(), 2);
    assert_eq!(sequence.chords()[0], chord("Ctrl+K", other()));
    assert_eq!(sequence.chords()[1], chord("Ctrl+T", other()));
    assert_eq!(sequence.to_string(), "Ctrl+K Ctrl+T");
    assert_eq!(
        KeySequence::parse_with("Ctrl+K Ctrl+T", other()).expect("a valid sequence"),
        sequence
    );
}

#[test]
fn reports_malformed_chords() {
    assert_eq!(Chord::parse_with("", other()), Err(ChordError::Empty));
    assert_eq!(Chord::parse_with("   ", other()), Err(ChordError::Empty));
    assert_eq!(
        Chord::parse_with("Ctrl+", other()),
        Err(ChordError::MissingKey)
    );
    assert_eq!(
        Chord::parse_with("Ctrl++K", other()),
        Err(ChordError::EmptyToken)
    );
    assert_eq!(
        Chord::parse_with("Hyper+K", other()),
        Err(ChordError::UnknownToken("Hyper".to_owned()))
    );
    assert_eq!(
        Chord::parse_with("Ctrl+Nope", other()),
        Err(ChordError::UnknownToken("Nope".to_owned()))
    );
    assert_eq!(
        Chord::parse_with("Ctrl+F25", other()),
        Err(ChordError::UnknownToken("F25".to_owned()))
    );
    assert_eq!(
        KeySequence::parse_with("   ", other()),
        Err(ChordError::Empty)
    );
}

#[test]
fn finds_conflicting_bindings() {
    let shared = KeySequence::parse_with("Ctrl+K", other()).expect("a valid sequence");
    let mut bindings = Keybindings::new();
    bindings.bind("a:one", vec![shared.clone()]);
    bindings.bind("b:two", vec![shared.clone()]);
    bindings.bind(
        "c:three",
        vec![KeySequence::parse_with("Ctrl+J", other()).unwrap()],
    );

    let conflicts = bindings.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].sequence, shared);
    assert_eq!(conflicts[0].commands, ["a:one", "b:two"]);
    assert_eq!(conflicts[0].warning().kind, WarningKind::Conflict);

    let mut three = conflicts;
    three[0].commands.push("d:four".to_owned());
    assert_eq!(three[0].commands.len(), 3);
}

#[test]
fn a_command_bound_twice_is_not_a_cross_command_conflict() {
    let shared = KeySequence::parse_with("Ctrl+K", other()).expect("a valid sequence");
    let mut bindings = Keybindings::new();
    bindings.bind("a:one", vec![shared.clone(), shared]);
    assert!(bindings.conflicts().is_empty());
}

#[test]
fn custom_hotkeys_replace_defaults_and_report_conflicts() {
    let loaded = Settings::parse(
        r#"
[hotkeys]
"switcher:open" = "Mod+K"
"custom:cmd" = "Mod+K"
"editor:demo" = "Ctrl+K Ctrl+T"
"#,
    )
    .expect("valid TOML");

    let settings = loaded.value;
    assert_eq!(
        settings.hotkeys.bindings_for(commands::QUICK_SWITCHER),
        [KeySequence::parse("Mod+K").expect("valid")]
    );
    assert_eq!(
        settings.hotkeys.bindings_for("editor:demo"),
        [KeySequence::parse("Ctrl+K Ctrl+T").expect("valid")]
    );

    let conflicts = settings.hotkeys.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].commands, ["custom:cmd", "switcher:open"]);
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
    )
    .expect("valid TOML");

    assert_eq!(
        loaded.value.hotkeys.bindings_for(commands::QUICK_SWITCHER),
        [KeySequence::parse("Mod+O").expect("valid")]
    );
    assert_eq!(
        loaded.value.hotkeys.bindings_for("settings:open"),
        [KeySequence::parse("Mod+,").expect("valid")]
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
    assert_eq!(bindings.len(), 11);
    assert!(!bindings.is_empty());
}

#[test]
fn builds_a_chord_from_its_parts() {
    let built = Chord::new(
        Key::Character('k'),
        core_config::Modifiers {
            control: true,
            ..core_config::Modifiers::default()
        },
    );
    assert_eq!(built, chord("Ctrl+K", other()));
    assert_eq!(built.to_string(), "Ctrl+K");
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
