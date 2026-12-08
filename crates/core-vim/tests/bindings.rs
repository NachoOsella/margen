use core_config::Vim;
use core_vim::{
    EDITOR_ACTIONS, NAV_ACTIONS, READING_ACTIONS, VimNavAction, VimNavEngine, VimNavOutcome,
    VimReadingAction, VimReadingEngine, VimReadingOutcome, format_sequence, is_editor_action,
    parse_sequence,
};

#[test]
fn vim_notation_round_trips_named_keys_modifiers_and_unicode() {
    for keys in [
        "gg",
        "<C-d><C-u><C-o><C-i><C-r><C-w>h",
        "<Space><S-Space><Esc><CR>",
        "H$^]][[",
        "á\u{1f3b5}",
        "<<",
        "<lt><lt>>",
        "<S-a><A-S-x><M-Left><C-[>",
        "<Tab><BS><Del><Up><Down><Left><Right><Home><End><PageUp><PageDown>",
    ] {
        let sequence = parse_sequence(keys).unwrap();
        assert_eq!(
            parse_sequence(&format_sequence(&sequence)).unwrap(),
            sequence,
            "{keys}"
        );
    }
    assert!(parse_sequence("<Hyper-k>").is_err());
    assert!(parse_sequence("\n").is_err());
}

#[test]
fn reading_honors_counts_defaults_and_custom_overrides() {
    use VimReadingOutcome::{Action, Ignored, Pending};
    let mut engine = VimReadingEngine::new();
    let mut config = Vim {
        scroll_step_lines: 4,
        ..Vim::default()
    };
    for (keys, expected) in [
        ("5j", Action(VimReadingAction::ScrollDown(20))),
        ("2]]", Action(VimReadingAction::NextHeading(2))),
        ("gt", Action(VimReadingAction::NextTab)),
        ("gg", Action(VimReadingAction::ScrollTop)),
        ("<C-h>", Action(VimReadingAction::FocusPaneLeft)),
        ("<C-l>", Action(VimReadingAction::FocusPaneRight)),
        ("<C-w>h", Action(VimReadingAction::FocusExplorer)),
        ("<C-w>l", Action(VimReadingAction::FocusPaneRight)),
        ("<C-w>w", Action(VimReadingAction::CyclePane)),
        ("<S-Space>", Action(VimReadingAction::PageUp)),
        ("g<Esc>", Pending(String::new())),
        ("g", Pending("g".into())),
    ] {
        let mut outcome = Ignored;
        for key in parse_sequence(keys).unwrap() {
            outcome = engine.handle_key(key, &config);
        }
        assert_eq!(outcome, expected, "{keys}");
    }
    engine.reset();
    config.reading.extend([
        ("q".into(), "quick_switcher".into()),
        ("gg".into(), "".into()),
        ("<C-h>".into(), "focus_pane_right".into()),
        ("<C-l>".into(), "focus_pane_left".into()),
        ("<C-w>h".into(), "focus_pane_left".into()),
        ("j".into(), "scroll_up".into()),
        ("kk".into(), "scroll_down".into()),
    ]);
    for (keys, expected) in [
        ("q", Action(VimReadingAction::QuickSwitcher)),
        ("gg", Ignored),
        ("<C-h>", Action(VimReadingAction::FocusPaneRight)),
        ("<C-l>", Action(VimReadingAction::FocusPaneLeft)),
        ("<C-w>h", Action(VimReadingAction::FocusPaneLeft)),
        ("3j", Action(VimReadingAction::ScrollUp(12))),
        ("kk", Action(VimReadingAction::ScrollDown(4))),
    ] {
        let mut outcome = Ignored;
        for key in parse_sequence(keys).unwrap() {
            outcome = engine.handle_key(key, &config);
        }
        assert_eq!(outcome, expected, "{keys}");
    }
}

#[test]
fn navigation_honors_counts_focus_and_custom_overrides() {
    use VimNavOutcome::{Action, Ignored, Pending};
    let mut engine = VimNavEngine::new();
    let mut config = Vim::default();
    config.navigation.extend([
        ("<C-l>".into(), "open_search".into()),
        ("Zz".into(), "open_in_new_tab".into()),
        ("D".into(), "".into()),
    ]);
    for (keys, expected) in [
        ("3j", Action(VimNavAction::MoveDown(3))),
        ("gg", Action(VimNavAction::First)),
        ("gT", Action(VimNavAction::PrevTab)),
        ("<CR>", Action(VimNavAction::Open)),
        ("zM", Action(VimNavAction::CollapseAll)),
        ("zR", Action(VimNavAction::ExpandAll)),
        ("<C-h>", Ignored),
        ("<C-l>", Action(VimNavAction::OpenSearch)),
        ("<C-w>l", Action(VimNavAction::FocusNote)),
        ("<Esc>", Action(VimNavAction::FocusNote)),
        ("g<Esc>", Pending(String::new())),
        ("Zz", Action(VimNavAction::OpenInNewTab)),
        ("D", Ignored),
    ] {
        let mut outcome = Ignored;
        for key in parse_sequence(keys).unwrap() {
            outcome = engine.handle_key(key, &config);
        }
        assert_eq!(outcome, expected, "{keys}");
    }
}

#[test]
fn editor_catalog_names_actions_with_valid_default_sequences() {
    for &(id, sequence) in EDITOR_ACTIONS {
        assert!(is_editor_action(id), "{id}");
        if !sequence.is_empty() {
            assert!(parse_sequence(sequence).is_ok(), "{id}: {sequence}");
        }
    }
    assert!(is_editor_action("editor:save"));
    assert!(!is_editor_action("unknown_action"));
}

#[test]
fn catalogs_name_reachable_actions() {
    for &(id, sequence) in READING_ACTIONS {
        let mut engine = VimReadingEngine::new();
        let mut config = Vim::default();
        let sequence = if sequence.is_empty() {
            config.reading.insert("q".into(), id.into());
            "q"
        } else {
            sequence
        };
        let mut outcome = VimReadingOutcome::Ignored;
        for key in parse_sequence(sequence).unwrap() {
            outcome = engine.handle_key(key, &config);
        }
        assert!(
            matches!(outcome, VimReadingOutcome::Action(action) if action.id() == id),
            "{id}"
        );
    }
    for &(id, sequence) in NAV_ACTIONS {
        let mut engine = VimNavEngine::new();
        let config = Vim::default();
        let mut outcome = VimNavOutcome::Ignored;
        for key in parse_sequence(sequence).unwrap() {
            outcome = engine.handle_key(key, &config);
        }
        assert!(
            matches!(outcome, VimNavOutcome::Action(action) if action.id() == id),
            "{id}"
        );
    }
}

#[test]
fn navigation_previews_with_space_and_returns_to_note() {
    let config = Vim::default();
    for (keys, expected) in [
        ("<Space>", VimNavAction::Preview),
        ("<C-l>", VimNavAction::FocusNote),
        ("<C-w>w", VimNavAction::FocusNote),
        ("<C-w>l", VimNavAction::FocusNote),
        ("q", VimNavAction::FocusNote),
        ("<Esc>", VimNavAction::FocusNote),
    ] {
        let mut engine = VimNavEngine::new();
        let mut outcome = VimNavOutcome::Ignored;
        for key in parse_sequence(keys).unwrap() {
            outcome = engine.handle_key(key, &config);
        }
        assert_eq!(outcome, VimNavOutcome::Action(expected), "{keys}");
    }
}

#[test]
fn reading_binds_question_mark_to_backward_find() {
    let mut engine = VimReadingEngine::new();
    let key = parse_sequence("?").unwrap()[0];
    assert_eq!(
        engine.handle_key(key, &Vim::default()),
        VimReadingOutcome::Action(core_vim::VimReadingAction::OpenFindBackward)
    );
}
