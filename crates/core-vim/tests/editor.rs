use core_config::Vim;
use core_vim::{
    VimEditorAction as Action, VimEditorEngine, VimEditorOutcome, VimMode, format_sequence,
    parse_sequence,
};

struct Edit {
    engine: VimEditorEngine,
    config: Vim,
    text: String,
    selection: (usize, usize),
    now: u64,
}

impl Edit {
    fn new(text: &str) -> Self {
        Self {
            engine: VimEditorEngine::new(false),
            config: Vim {
                use_system_clipboard: false,
                ..Vim::default()
            },
            text: text.into(),
            selection: (0, 0),
            now: 1,
        }
    }

    fn apply(&mut self, outcome: &VimEditorOutcome) {
        for patch in &outcome.edits {
            assert!(self.text.is_char_boundary(patch.range.start));
            assert!(self.text.is_char_boundary(patch.range.end));
            self.text
                .replace_range(patch.range.clone(), &patch.replacement);
        }
        if let Some((anchor, focus)) = outcome.selection {
            assert!(self.text.is_char_boundary(anchor));
            assert!(self.text.is_char_boundary(focus));
            self.selection = (anchor, focus);
        }
    }

    fn keys(&mut self, sequence: &str) -> VimEditorOutcome {
        let keys = parse_sequence(sequence).unwrap();
        assert_eq!(parse_sequence(&format_sequence(&keys)).unwrap(), keys);
        let mut last = VimEditorOutcome::default();
        for key in keys {
            let (anchor, focus) = self.selection;
            last = self
                .engine
                .handle_key(&self.text, anchor, focus, key, &self.config, self.now);
            self.apply(&last);
            self.now += 1;
        }
        last
    }

    fn tick(&mut self, at: u64) -> Option<VimEditorOutcome> {
        self.now = at;
        let (anchor, focus) = self.selection;
        let outcome = self
            .engine
            .tick(&self.text, anchor, focus, &self.config, at)?;
        self.apply(&outcome);
        Some(outcome)
    }

    fn at(&mut self, pos: usize) {
        self.selection = (pos, pos);
    }

    fn cursor_at(&self, expected: &str) {
        let (anchor, focus) = self.selection;
        assert_eq!(anchor, focus);
        assert!(
            self.text[focus..].starts_with(expected),
            "expected {expected:?}, at {:?}",
            &self.text[focus..]
        );
    }
}

#[test]
fn vertical_motions_keep_the_column_and_visual_uses_inclusive_utf8_endpoints() {
    let mut edit = Edit::new("ábcde\nx\nñ\u{1f3b5}xyz\n");
    edit.keys("3l");
    edit.cursor_at("d");
    edit.keys("j");
    edit.cursor_at("x");
    edit.keys("j");
    edit.cursor_at("y");
    edit.keys("0v2l");
    assert_eq!(
        &edit.text[edit.selection.0..edit.selection.1],
        "ñ\u{1f3b5}x"
    );
    edit.keys("o");
    assert_eq!(
        &edit.text[edit.selection.1..edit.selection.0],
        "ñ\u{1f3b5}x"
    );
    edit.keys("d");
    assert_eq!(edit.text, "ábcde\nx\nyz\n");
    assert_eq!(edit.engine.mode(), VimMode::Normal);
    edit.cursor_at("y");
}

#[test]
fn external_visual_cursor_extends_in_both_directions_and_delete_uses_it() {
    let mut edit = Edit::new("xáñ中z");
    edit.at(3);
    edit.keys("v");

    edit.selection = edit.engine.sync_visual_cursor(&edit.text, 6).unwrap();
    assert_eq!(edit.selection, (3, 8));
    edit.selection = edit.engine.sync_visual_cursor(&edit.text, 2).unwrap();
    assert_eq!(edit.selection, (5, 1));

    edit.keys("d");
    assert_eq!(edit.text, "x中z");
    assert_eq!(edit.engine.register().text, "áñ");
    assert_eq!(edit.engine.mode(), VimMode::Normal);
}

#[test]
fn external_visual_line_cursor_extends_whole_lines_for_yank_and_delete() {
    let mut edit = Edit::new("one\r\ntwo\r\nthree\r\nfour");
    edit.at(6);
    edit.keys("V");

    edit.selection = edit.engine.sync_visual_cursor(&edit.text, 12).unwrap();
    assert_eq!(edit.selection, (5, 17));
    let yank = edit.keys("y");
    assert!(yank.edits.is_empty());
    assert_eq!(edit.engine.register().text, "two\r\nthree\r\n");
    assert!(edit.engine.register().linewise);

    edit.at(6);
    edit.keys("V");
    edit.selection = edit.engine.sync_visual_cursor(&edit.text, 1).unwrap();
    assert_eq!(edit.selection, (10, 0));
    edit.keys("d");
    assert_eq!(edit.text, "three\r\nfour");
    assert_eq!(edit.engine.register().text, "one\r\ntwo\r\n");
    assert!(edit.engine.register().linewise);
}

#[test]
fn external_visual_cursor_initializes_and_clamps_the_origin() {
    let mut engine = VimEditorEngine::new(false);
    engine.set_mode(VimMode::Visual);
    assert_eq!(engine.sync_visual_cursor("abé", usize::MAX), Some((2, 4)));
    assert_eq!(engine.sync_visual_cursor("ñ", 0), Some((0, 2)));
}

#[test]
fn external_visual_cursor_is_ignored_in_normal_and_insert_modes() {
    for start_in_insert in [false, true] {
        let mut engine = VimEditorEngine::new(start_in_insert);
        assert_eq!(engine.sync_visual_cursor("text", 2), None);
    }
}

#[test]
fn operators_compose_counts_and_dot_replays_a_change_at_the_new_caret() {
    let mut edit = Edit::new("uno dos tres cuatro cinco seis siete ocho nueve");
    assert_eq!(edit.keys("2d").pending_display, "2d");
    assert_eq!(edit.keys("2").pending_display, "2d2");
    edit.keys("w");
    assert_eq!(edit.text, "cinco seis siete ocho nueve");
    edit.keys("2.");
    assert_eq!(edit.text, "siete ocho nueve");
    edit.keys("cwñ<Esc>w.");
    assert_eq!(edit.text, "ñ ñ nueve");
    edit.keys("w2r\u{1f389}");
    assert_eq!(edit.text, "ñ ñ \u{1f389}\u{1f389}eve");
}

#[test]
fn insert_escape_flushes_on_timeout_or_mismatch_without_losing_characters() {
    let mut edit = Edit::new("á");
    edit.config.escape_sequence = "jk".into();
    let pending = edit.keys("Aj");
    assert_eq!(pending.pending_display, "j");
    assert_eq!(edit.text, "á");
    let deadline = pending.sequence_deadline_ms.unwrap();
    assert!(edit.tick(deadline - 1).is_none());
    assert_eq!(edit.tick(deadline).unwrap().mode, VimMode::Insert);
    edit.keys("jñjk");
    assert_eq!(edit.text, "ájjñ");
    assert_eq!(edit.engine.mode(), VimMode::Normal);
    edit.cursor_at("ñ");
    edit.config.escape_sequence = "jj".into();
    edit.keys("Ajj");
    assert_eq!(edit.text, "ájjñ");
    edit.keys("A<C-[>");
    assert_eq!(edit.engine.mode(), VimMode::Normal);
}

#[test]
fn remaps_can_wait_fall_back_expand_to_actions_and_avoid_cycles() {
    let mut edit = Edit::new("  ñandú");
    edit.config.normal.extend([
        ("H".into(), "^".into()),
        ("HH".into(), "$".into()),
        ("L".into(), "H".into()),
        ("Q".into(), "Z".into()),
        ("Z".into(), "Q".into()),
        ("S".into(), "save".into()),
    ]);
    let pending = edit.keys("L");
    assert_eq!(pending.pending_display, "H");
    edit.tick(pending.sequence_deadline_ms.unwrap()).unwrap();
    edit.cursor_at("ñandú");
    edit.keys("HH");
    edit.cursor_at("ú");
    assert_eq!(edit.keys("Q").pending_display, "");
    assert_eq!(edit.keys("S").actions, [Action::Save]);
    edit.config.insert.insert("ñj".into(), "<Esc>".into());
    edit.keys("Añx");
    assert_eq!(edit.text, "  ñandúñx");
    edit.keys("ñj");
    assert_eq!(edit.engine.mode(), VimMode::Normal);
    edit.config.normal.insert("gg".into(), "gg".into());
    edit.keys("gg");
    assert_eq!(edit.selection, (2, 2));
}

#[test]
fn linewise_changes_and_put_preserve_newlines_and_indentation() {
    let mut edit = Edit::new("  café\r\n  ñandú\r\nfin");
    edit.keys("Vjy");
    assert_eq!(edit.engine.register().text, "  café\r\n  ñandú\r\n");
    assert!(edit.engine.register().linewise);
    edit.keys("Gp");
    assert_eq!(edit.text, "  café\r\n  ñandú\r\nfin\r\n  café\r\n  ñandú");
    edit.keys("Gdd");
    assert_eq!(edit.text, "  café\r\n  ñandú\r\nfin\r\n  café");
    edit.keys("ggccá<Esc>");
    assert_eq!(edit.text, "  á\r\n  ñandú\r\nfin\r\n  café");
    edit.keys("2>>");
    assert_eq!(edit.text, "    á\r\n    ñandú\r\nfin\r\n  café");
    edit.keys("2<<");
    assert_eq!(edit.text, "  á\r\n  ñandú\r\nfin\r\n  café");
}

#[test]
fn text_objects_and_find_handle_unicode_and_nested_pairs() {
    let mut edit = Edit::new("(á [é (í)] ó) \"ñ\\\"u\" aéaéaé");
    edit.keys("fíci(\u{1f3b5}<Esc>");
    assert_eq!(edit.text, "(á [é (\u{1f3b5})] ó) \"ñ\\\"u\" aéaéaé");
    edit.keys("di[");
    assert_eq!(edit.text, "(á [] ó) \"ñ\\\"u\" aéaéaé");
    edit.keys("f\"di\"");
    assert_eq!(edit.text, "(á [] ó) \"\" aéaéaé");
    edit.keys("fété;");
    assert_eq!(&edit.text[edit.selection.1..], "aé");
    edit.keys(",");
    assert_eq!(&edit.text[edit.selection.1..], "aéaé");
}

#[test]
fn visual_object_and_line_delete_are_exact() {
    let mut edit = Edit::new("text 'áñ' last\nblank\n\nfinal");
    edit.keys("f'vi'");
    assert_eq!(&edit.text[edit.selection.0..edit.selection.1], "áñ");
    edit.keys("c\u{1f3b5}<Esc>");
    assert_eq!(edit.text, "text '\u{1f3b5}' last\nblank\n\nfinal");
    edit.keys("Vjd");
    assert_eq!(edit.text, "\nfinal");
    edit.keys("Gdap");
    assert_eq!(edit.text, "");
}

#[test]
fn clipboard_effects_keep_exact_register_semantics_and_repeat_the_put() {
    let mut edit = Edit::new("uno\ndos");
    edit.config.use_system_clipboard = true;
    assert_eq!(
        edit.keys("yy").actions,
        [Action::YankToClipboard("uno\n".into())]
    );
    assert_eq!(
        edit.keys("2p").actions,
        [Action::RequestPasteFromClipboard {
            before: false,
            count: 2
        }]
    );
    let put = edit
        .engine
        .apply_pasted_text(&edit.text, 0, 0, "uno\n", false, 2);
    edit.apply(&put);
    assert_eq!(edit.text, "uno\nuno\nuno\ndos");
    edit.keys("G.");
    assert_eq!(edit.text, "uno\nuno\nuno\ndos\nuno\nuno");
    assert_eq!(
        edit.keys("?").actions,
        [Action::OpenFind { backward: true }]
    );
    assert_eq!(
        edit.keys("#").actions,
        [Action::SearchWordUnderCursor {
            word: "uno".into(),
            backward: true
        }]
    );
    assert_eq!(edit.keys("<C-w>l").actions, [Action::FocusPaneRight]);
}

#[test]
fn invalid_utf8_offsets_clamp_even_when_replacing_or_selecting_text() {
    let mut edit = Edit::new("á\u{1f3b5}\r\nñ");
    edit.at(1);
    edit.keys("x");
    assert_eq!(edit.text, "\u{1f3b5}\r\nñ");
    edit.at(100);
    edit.keys("Rá<Esc>");
    assert_eq!(edit.text, "\u{1f3b5}\r\ná");
    edit.at(2);
    edit.keys("v");
    assert_eq!(&edit.text[edit.selection.0..edit.selection.1], "\u{1f3b5}");
    edit.engine.set_mode(VimMode::Replace);
    edit.at("\u{1f3b5}\r".len());
    edit.keys("é<Esc>");
    assert_eq!(edit.text, "\u{1f3b5}é\r\ná");
}

#[test]
fn deleting_a_terminated_line_preserves_the_previous_line_ending() {
    let mut edit = Edit::new("uno\ndos\n");
    edit.keys("jdd");
    assert_eq!(edit.text, "uno\n");
    edit.keys("dd");
    assert_eq!(edit.text, "uno");
    edit.keys("dj");
    assert_eq!(edit.text, "uno");
}

#[test]
fn word_and_paragraph_motions_cross_blank_crlf_lines() {
    let mut edit = Edit::new("á\r\n\r\nniño otra\r\n\r\nfinal");
    edit.keys("w");
    assert_eq!(edit.selection.1, "á\r\n".len());
    edit.keys("w");
    edit.cursor_at("niño");
    edit.keys("e");
    edit.cursor_at("o otra");
    edit.keys("B");
    edit.cursor_at("niño");
    edit.keys("}");
    assert_eq!(edit.selection.1, "á\r\n\r\nniño otra\r\n".len());
}
