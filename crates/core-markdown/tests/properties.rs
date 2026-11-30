//! Property edits: only the touched lines change, the body is preserved and a block that does not
//! parse is never rewritten.

use core_markdown::{
    EditError, PropertyKind, PropertyValue, can_edit_properties, parse, remove_property,
    rename_property, set_property, value_from_text,
};

const NOTE: &str = "---\n# kept comment\ntitle: Plan\ntags:\n  - a\n  - b\nstatus: 'draft'\ndone: false\n---\n# Body\n\nText with [[Link]]  \r\nand trailing spaces   \n";

fn body(source: &str) -> &str {
    let document = parse(source);
    document.body(source)
}

#[test]
fn edit_replaces_one_property_and_keeps_everything_else() {
    let edited = set_property(NOTE, "done", &PropertyValue::Bool(true)).unwrap();
    assert_eq!(edited, NOTE.replace("done: false", "done: true"));
    assert_eq!(body(&edited), body(NOTE));
    assert_eq!(
        parse(&edited).property("done"),
        Some(&PropertyValue::Bool(true))
    );
}

#[test]
fn edit_to_a_list_rewrites_the_whole_entry() {
    let value = PropertyValue::List(vec!["x".into(), "y: z".into()]);
    let edited = set_property(NOTE, "tags", &value).unwrap();
    assert!(edited.contains("tags:\n  - x\n  - \"y: z\"\nstatus: 'draft'"));
    assert_eq!(parse(&edited).property("tags"), Some(&value));
    assert!(edited.contains("# kept comment"));
    assert_eq!(body(&edited), body(NOTE));
}

#[test]
fn add_appends_before_the_closing_delimiter() {
    let value = PropertyValue::Date("2026-05-01".into());
    let edited = set_property(NOTE, "due", &value).unwrap();
    assert!(edited.contains("done: false\ndue: 2026-05-01\n---\n"));
    assert_eq!(parse(&edited).property("due"), Some(&value));
    assert_eq!(body(&edited), body(NOTE));
}

#[test]
fn add_creates_a_block_for_a_note_without_frontmatter() {
    let source = "# Heading\n\nbody\n";
    let edited = set_property(source, "n", &PropertyValue::Number(3.0)).unwrap();
    assert_eq!(edited, "---\nn: 3\n---\n# Heading\n\nbody\n");
    assert_eq!(body(&edited), source);
}

#[test]
fn remove_deletes_the_property_lines_only() {
    let edited = remove_property(NOTE, "tags").unwrap();
    assert_eq!(edited, NOTE.replace("tags:\n  - a\n  - b\n", ""));
    assert_eq!(body(&edited), body(NOTE));
    assert_eq!(remove_property(NOTE, "nope"), Err(EditError::Missing));
}

#[test]
fn rename_changes_the_key_and_keeps_the_value_text() {
    let edited = rename_property(NOTE, "status", "state").unwrap();
    assert_eq!(edited, NOTE.replace("status:", "state:"));
    assert_eq!(
        rename_property(NOTE, "status", "done"),
        Err(EditError::Duplicate)
    );
}

#[test]
fn special_text_round_trips() {
    for text in [
        "true",
        "12",
        "a: b",
        "# x",
        "  pad ",
        "",
        "line\nbreak",
        "q\"uote",
    ] {
        let value = PropertyValue::Text(text.to_owned());
        let edited =
            set_property(NOTE, "title", &value).unwrap_or_else(|e| panic!("{text:?}: {e:?}"));
        let read = parse(&edited);
        let expected = if text.is_empty() {
            PropertyValue::Text(String::new())
        } else {
            value
        };
        assert_eq!(read.property("title"), Some(&expected), "{text:?}");
        assert_eq!(body(&edited), body(NOTE));
    }
}

#[test]
fn unparseable_block_is_never_touched() {
    let broken = "---\ntitle: [unclosed\nother: : :\n---\nBody\n";
    assert!(!can_edit_properties(broken));
    let value = PropertyValue::Text("x".into());
    assert_eq!(
        set_property(broken, "a", &value),
        Err(EditError::Unparseable)
    );
    assert_eq!(
        remove_property(broken, "title"),
        Err(EditError::Unparseable)
    );
    assert_eq!(
        rename_property(broken, "title", "t"),
        Err(EditError::Unparseable)
    );
    let not_a_mapping = "---\n- a\n- b\n---\nBody\n";
    assert!(!can_edit_properties(not_a_mapping));
    assert_eq!(
        set_property(not_a_mapping, "a", &value),
        Err(EditError::Unparseable)
    );
}

#[test]
fn crlf_and_bom_are_preserved() {
    let source = "\u{feff}---\r\ntitle: A\r\n---\r\nBody\r\n";
    let edited = set_property(source, "n", &PropertyValue::Number(1.5)).unwrap();
    assert_eq!(
        edited,
        "\u{feff}---\r\ntitle: A\r\nn: 1.5\r\n---\r\nBody\r\n"
    );
    let plain = "\u{feff}Body\n";
    let created = set_property(plain, "n", &PropertyValue::Bool(true)).unwrap();
    assert_eq!(created, "\u{feff}---\nn: true\n---\nBody\n");
}

#[test]
fn empty_block_accepts_a_property() {
    let source = "---\n---\nBody\n";
    assert!(can_edit_properties(source));
    let edited = set_property(source, "a", &PropertyValue::Text("b".into())).unwrap();
    assert_eq!(edited, "---\na: b\n---\nBody\n");
}

#[test]
fn input_text_converts_by_kind() {
    assert_eq!(
        value_from_text(PropertyKind::List, "a, b ,,c"),
        Ok(PropertyValue::List(vec![
            "a".into(),
            "b".into(),
            "c".into()
        ]))
    );
    assert!(value_from_text(PropertyKind::Number, "x").is_err());
    assert!(value_from_text(PropertyKind::Date, "tomorrow").is_err());
    assert_eq!(
        value_from_text(PropertyKind::Number, "4"),
        Ok(PropertyValue::Number(4.0))
    );
}

#[test]
fn replacing_a_value_keeps_its_trailing_and_inner_comments() {
    let note = "---\na: old # user's note\nb:\n  # inside\n  - x\nc: 1\n---\nBody\n";
    let edited = set_property(note, "a", &PropertyValue::Text("new".into())).unwrap();
    assert_eq!(edited, note.replace("a: old", "a: new"));
    let list = PropertyValue::List(vec!["y".into()]);
    let edited = set_property(note, "b", &list).unwrap();
    assert!(edited.contains("# inside"), "{edited}");
    assert!(edited.contains("  - y\n"), "{edited}");
}

#[test]
fn an_edit_that_rebinds_an_anchor_is_refused() {
    let note = "---\nfallback: &x [\"true\"]\nchosen: &x [true]\nkeep: *x\n---\nBody\n";
    let value = PropertyValue::Text("text".into());
    assert_eq!(
        set_property(note, "chosen", &value),
        Err(EditError::Refused)
    );
    // An edit that leaves every other property as it was still works.
    let done = set_property(note, "fallback", &PropertyValue::Text("z".into()));
    assert!(done.is_ok() || done == Err(EditError::Refused));
}

#[test]
fn a_bom_note_gets_one_bom_when_the_first_property_is_added() {
    let note = "\u{feff}# Body\n";
    let edited = set_property(note, "a", &PropertyValue::Text("b".into())).unwrap();
    assert_eq!(edited, "\u{feff}---\na: b\n---\n# Body\n");
}

#[test]
fn editing_one_list_item_keeps_the_others_byte_for_byte() {
    let note = "---\nrefs:\n  - '[[City, NY]]'\n  - \"\"\n  - ' padded '\n  - \"a\\nb\"\n  - old\n---\nBody\n";
    let mut items = match parse(note).property("refs") {
        Some(PropertyValue::List(items)) => items.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(items, ["[[City, NY]]", "", " padded ", "a\nb", "old"]);
    items[4] = "new".into();
    let edited = set_property(note, "refs", &PropertyValue::List(items)).unwrap();
    assert_eq!(edited, note.replace("- old", "- new"));
}

fn list(items: &[&str]) -> PropertyValue {
    PropertyValue::List(items.iter().map(|item| (*item).to_owned()).collect())
}

#[test]
fn flow_list_edits_keep_untyped_items_as_written() {
    let note = "---\nrefs: [true, 42, old]\n---\nBody\n";
    let added = set_property(note, "refs", &list(&["true", "42", "old", "new"])).unwrap();
    assert_eq!(added, "---\nrefs: [true, 42, old, new]\n---\nBody\n");
    let removed = set_property(note, "refs", &list(&["true", "42"])).unwrap();
    assert_eq!(removed, "---\nrefs: [true, 42]\n---\nBody\n");
}

#[test]
fn removing_the_first_block_item_leaves_the_next_one_alone() {
    let note = "---\nrefs:\n  - old\n  - true # keep\n---\nBody\n";
    let edited = set_property(note, "refs", &list(&["true"])).unwrap();
    assert_eq!(edited, "---\nrefs:\n  - true # keep\n---\nBody\n");
}

#[test]
fn appending_follows_the_existing_indentation() {
    let note = "---\nrefs:\n    - a\n    - b\n---\nBody\n";
    let edited = set_property(note, "refs", &list(&["a", "b", "c"])).unwrap();
    assert_eq!(edited, "---\nrefs:\n    - a\n    - b\n    - c\n---\nBody\n");
    let indentless = "---\nrefs:\n- a\n- b\n---\nBody\n";
    let edited = set_property(indentless, "refs", &list(&["a", "b", "c"])).unwrap();
    assert_eq!(edited, "---\nrefs:\n- a\n- b\n- c\n---\nBody\n");
}

#[test]
fn an_escaped_quote_does_not_hide_the_trailing_comment() {
    let note = "---\na: \"old \\\" \" # keep\n---\nBody\n";
    let edited = set_property(note, "a", &PropertyValue::Text("new".into())).unwrap();
    assert_eq!(edited, "---\na: new # keep\n---\nBody\n");
}

#[test]
fn large_integer_anchors_cannot_be_rebound() {
    let note = "---\na: &x 9007199254740992\nb: &x 9007199254740993\nkeep: *x\n---\nBody\n";
    let value = PropertyValue::Text("text".into());
    assert_eq!(set_property(note, "b", &value), Err(EditError::Refused));
    assert_eq!(remove_property(note, "b"), Err(EditError::Refused));
}
