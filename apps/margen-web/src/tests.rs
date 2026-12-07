use core_github::PairingPayload;
use core_vault::VaultPath;
use core_web::{CacheBackend, SESSION_META_KEY};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::*;
use crate::{
    engine::{Command, preview::ready},
    state::Pane,
};

fn runtime(name: &str, size: (f32, f32)) -> Runtime<WebAppState> {
    let mut state = WebAppState::default();
    scene(name, &mut state);
    let mut rt = Runtime::new(state, app_view, size, Env::new(true, 1.0));
    rt.on_key = Some(key);
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn click(rt: &mut Runtime<WebAppState>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
}

fn press(rt: &mut Runtime<WebAppState>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.frame(0.0);
}

fn type_text(rt: &mut Runtime<WebAppState>, value: &str) {
    press(rt, Key::Text(value.to_owned()));
}

fn has_text(rt: &Runtime<WebAppState>, expected: &str) -> bool {
    rt.elements().iter().any(|el| {
        el.text
            .as_deref()
            .is_some_and(|text| text.contains(expected))
    })
}

#[test]
fn signin_validates_fields_and_switches_language_and_theme() {
    let mut rt = runtime("signin", (390.0, 844.0));
    assert!(has_text(&rt, "Scan the pairing QR"));
    click(&mut rt, "connect");
    assert!(has_text(&rt, "Enter a repository, branch, and token."));
    click(&mut rt, "language");
    assert!(has_text(&rt, "Conectar"));
    assert!(has_text(
        &rt,
        "Introduce el repositorio, la rama y el token."
    ));
    click(&mut rt, "theme");
    assert!(rt.state.light);
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.key.as_deref() == Some("theme") && el.label.as_deref() == Some("Oscuro"))
    );
    click(&mut rt, "theme");
    assert!(!rt.state.light);
}

#[test]
fn pairing_masks_credentials_and_sign_out_wipes_the_cache() {
    const SECRET: &str = "synthetic-secret-for-headless";
    let mut rt = runtime("signin", (390.0, 844.0));
    click(&mut rt, "token");
    type_text(&mut rt, SECRET);
    assert_eq!(rt.state.token.text, SECRET);
    assert!(!format!("{:?}", rt.elements()).contains(SECRET));
    rt.state.token.clear();

    ready(
        rt.state
            .preview
            .cache
            .put_file("Example.md", b"# Example\n"),
    )
    .unwrap();
    rt.update(|state, _| state.connecting = true);
    rt.frame(0.0);
    assert!(has_text(&rt, "Connecting…"));
    let fragment = "#token=synthetic-secret-for-headless&repo=demo%2Fvault&branch=main";
    let payload = PairingPayload::parse_fragment(fragment).unwrap();
    assert!(!format!("{payload:?}").contains(SECRET));
    rt.update(|state, tx| state.dispatch(Command::Boot(Ok(Some(payload))), tx));
    rt.frame(0.0);
    assert!(rt.find("workspace").is_some());
    assert!(has_text(&rt, "Example"));
    assert!(!format!("{:?}", rt.elements()).contains(SECRET));
    assert!(
        ready(rt.state.preview.cache.get_meta(SESSION_META_KEY))
            .unwrap()
            .is_some()
    );

    click(&mut rt, "menu");
    click(&mut rt, "sign-out");
    assert!(rt.find("signin").is_some());
    assert!(rt.state.token.text.is_empty());
    assert!(rt.state.vault.files.is_empty());
    assert!(rt.state.vault.index.is_empty());
    assert!(rt.state.preview.session.is_none());
    assert!(
        ready(rt.state.preview.cache.get_meta(SESSION_META_KEY))
            .unwrap()
            .is_none()
    );
    assert!(
        ready(rt.state.preview.cache.list_files())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn mobile_switches_panes_and_saves_multiline_markdown_locally() {
    let mut rt = runtime("mobile-files", (390.0, 844.0));
    assert!(rt.find("sidebar").is_none());
    assert!(rt.find("files-body").is_some());
    click(&mut rt, "file:Welcome.md");
    assert!(rt.find("note-body").is_some());
    click(&mut rt, "edit");
    assert!(rt.find("editor").is_some());
    press(&mut rt, Key::Enter);
    type_text(&mut rt, "Offline edit.");
    click(&mut rt, "save");
    let path = VaultPath::new("Welcome.md").unwrap();
    let bytes = ready(rt.state.preview.cache.get_file(path.as_str()))
        .unwrap()
        .unwrap();
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .ends_with("\n\nOffline edit.")
    );
    assert!(rt.state.preview.dirty_paths().contains(path.as_str()));
    assert!(has_text(&rt, "Offline edit."));
    click(&mut rt, "nav-search");
    type_text(&mut rt, "Offline edit");
    click(&mut rt, "result:Welcome.md");
    assert!(rt.state.pane == Pane::Note);
    click(&mut rt, "nav-study");
    assert!(rt.find("start-review").is_some());
}

#[test]
fn saving_an_outdated_draft_does_not_overwrite_the_new_version() {
    let mut rt = runtime("mobile-note", (390.0, 844.0));
    click(&mut rt, "edit");
    type_text(&mut rt, "Draft change.");
    let path = VaultPath::new("Welcome.md").unwrap();
    ready(
        rt.state
            .preview
            .save_note(&path, "# Changed on another device\n"),
    )
    .unwrap();
    click(&mut rt, "save");
    assert!(has_text(&rt, "The note changed during editing."));
    assert!(
        rt.state
            .draft
            .as_ref()
            .unwrap()
            .edit
            .text
            .contains("Draft change.")
    );
    assert_eq!(
        rt.state.preview.read_note(path.as_str()).as_deref(),
        Some("# Changed on another device\n")
    );
}

#[test]
fn resizing_switches_at_the_workspace_breakpoint() {
    let mut rt = runtime("mobile-note", (390.0, 844.0));
    for (width, wide) in [(720.0, true), (719.0, false)] {
        rt.set_viewport((width, 844.0), 1.0);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.find("sidebar").is_some(), wide);
        assert_eq!(rt.find("nav-note").is_none(), wide);
    }
}

#[test]
fn desktop_wikilink_navigates_with_the_sidebar_visible_and_hides_backlinks() {
    let mut rt = runtime("desktop-note", (1280.0, 800.0));
    assert!(rt.find("sidebar").is_some());
    let link = rt
        .elements()
        .into_iter()
        .find_map(|element| {
            element
                .key
                .filter(|key| key.starts_with("note-md-") && key.ends_with("-link-0"))
        })
        .expect("wikilink");
    click(&mut rt, &link);
    assert_eq!(rt.state.note.as_ref().unwrap().as_str(), "Notes/Rust.md");
    assert!(!has_text(&rt, "Backlinks"));
    assert!(rt.elements().into_iter().all(|element| {
        !element
            .key
            .as_deref()
            .is_some_and(|key| key.starts_with("backlink:"))
    }));
    assert!(rt.find("sidebar").is_some());
}

#[test]
fn using_a_conflict_copy_updates_the_original_and_closes_the_list() {
    const COPY: &str = "Welcome (conflict 2026-01-05).md";
    let mut rt = runtime("mobile-note", (390.0, 844.0));
    let path = VaultPath::new(COPY).unwrap();
    ready(rt.state.preview.save_note(&path, "# Remote welcome\n")).unwrap();
    rt.state.preview.meta.conflict_copies.push(COPY.to_owned());
    rt.update(|state, _| {
        state.vault = engine::Vault::from_store(&state.preview, demo_now().date());
        state.sync_status = engine::SyncStatus::from_store(&state.preview);
    });
    rt.frame(0.0);
    click(&mut rt, "menu");
    assert!(rt.find(&format!("use:{COPY}")).is_some());
    press(&mut rt, Key::Escape);
    assert!(!rt.state.menu_open);
    click(&mut rt, "conflicts");
    assert!(has_text(&rt, "Remote welcome"));
    click(&mut rt, &format!("use:{COPY}"));
    assert!(!rt.state.conflicts_open);
    assert!(rt.state.sync_status.conflicts.is_empty());
    assert!(has_text(&rt, "Remote welcome"));
    assert!(
        ready(rt.state.preview.cache.get_file(COPY))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        ready(rt.state.preview.cache.get_file("Welcome.md"))
            .unwrap()
            .as_deref(),
        Some(b"# Remote welcome\n".as_slice())
    );
}

#[test]
fn study_review_is_persisted_before_advancing_and_supports_keyboard() {
    let mut rt = runtime("mobile-study", (390.0, 844.0));
    click(&mut rt, "start-review");
    assert!(rt.find("rate-good").is_none());
    click(&mut rt, "reveal");
    assert!(rt.presented("rate-good").unwrap().0[3] >= 48.0);
    let first_id = rt.state.vault.queue.due[0].card_id.clone();
    click(&mut rt, "rate-good");
    let bytes = ready(rt.state.preview.cache.get_file(".app/study/reviews.jsonl"))
        .unwrap()
        .unwrap();
    let (log, rejected) = core_review::ReviewLog::parse(std::str::from_utf8(&bytes).unwrap());
    assert!(rejected.is_empty());
    assert!(log.records().any(|record| record.card_id == first_id
        && record.rating == core_review::Rating::Good
        && record.device == core_web::WEB_DEVICE));
    assert!(rt.find("reveal").is_some());
    type_text(&mut rt, " ");
    assert!(rt.find("rate-easy").is_some());
    type_text(&mut rt, "4");
    let remaining = match &rt.state.study {
        state::Study::Session { remaining, .. } => remaining.len(),
        _ => 0,
    };
    for _ in 0..remaining {
        type_text(&mut rt, "s");
    }
    assert!(has_text(&rt, "Session complete"));
    assert!(has_text(&rt, "2 cards reviewed"));
}

#[test]
fn settings_menu_switches_appearance_and_language_and_closes_with_escape() {
    let mut rt = runtime("mobile-note", (390.0, 844.0));
    assert!(rt.find("settings").is_none());
    click(&mut rt, "menu");
    assert!(rt.find("settings").is_some());
    assert!(has_text(&rt, "demo/vault"));
    click(&mut rt, "theme-light");
    assert!(rt.state.light);
    click(&mut rt, "theme-light");
    assert!(rt.state.light, "choosing the active option keeps it");
    click(&mut rt, "lang-es");
    assert!(rt.state.spanish);
    assert!(has_text(&rt, "Cerrar sesión"));
    click(&mut rt, "theme-dark");
    assert!(!rt.state.light);
    press(&mut rt, Key::Escape);
    assert!(rt.find("settings").is_none());
    assert!(rt.state.connected, "Escape only closes the menu");
}

#[test]
fn signing_out_with_pending_edits_requires_explicit_discard() {
    let mut rt = runtime("mobile-note", (390.0, 844.0));
    let path = rt.state.note.clone().unwrap();
    let source = "# Offline change\n\nThis edit has not reached GitHub.\n";
    ready(rt.state.preview.save_note(&path, source)).unwrap();

    click(&mut rt, "menu");
    click(&mut rt, "sign-out");
    assert!(rt.state.connected);
    assert_eq!(
        ready(rt.state.preview.cache.get_file(path.as_str()))
            .unwrap()
            .as_deref(),
        Some(source.as_bytes()),
        "the ordinary action does not wipe a pending edit"
    );
    assert!(rt.find("sign-out").is_none());

    click(&mut rt, "discard-sign-out");
    assert!(!rt.state.connected);
    assert!(
        ready(rt.state.preview.cache.get_file(path.as_str()))
            .unwrap()
            .is_none()
    );
}

#[test]
fn sign_out_waits_for_an_open_draft() {
    let mut rt = runtime("mobile-edit", (390.0, 844.0));
    assert!(rt.find("menu").is_none(), "editing hides the menu trigger");
    rt.update(|state, _| state.menu_open = true);
    rt.frame(0.0);
    click(&mut rt, "sign-out");
    assert!(rt.state.connected);
    assert!(rt.state.draft.is_some());
}

#[test]
fn deck_rows_start_a_review_for_that_deck_only() {
    let mut rt = runtime("mobile-study", (390.0, 844.0));
    let deck = rt
        .state
        .vault
        .overview
        .decks
        .iter()
        .find(|deck| deck.due + deck.new_count > 0 && deck.id.starts_with('#'))
        .expect("a tag deck with cards")
        .id
        .clone();
    click(&mut rt, &format!("deck:{deck}"));
    let state::Study::Session { remaining, .. } = &rt.state.study else {
        panic!("the deck started a session");
    };
    assert!(!remaining.is_empty());
    assert!(remaining.iter().all(|card| card.deck == deck));
    assert!(rt.find("reveal").is_some());
}

#[test]
fn exams_show_a_countdown_instead_of_raw_dates() {
    let rt = runtime("mobile-study", (390.0, 844.0));
    assert!(has_text(&rt, "14 days left"));
    assert!(has_text(&rt, "3 days overdue"));
    assert!(!has_text(&rt, "2026-01-19"));
}

#[test]
fn snippets_show_link_names_without_brackets() {
    let (text, ranges) = crate::explorer::clean_snippet(
        "See [[Notes/Rust|the guide]] and [[Cells#Nucleus]] now",
        std::iter::once(4..28).collect(),
    );
    assert_eq!(text, "See the guide and Cells now");
    assert_eq!(ranges, vec![4..13]);

    let (text, ranges) = crate::explorer::clean_snippet(
        "It links to [[Notes/Rust]] now",
        std::iter::once(20..24).collect(),
    );
    assert_eq!(text, "It links to Rust now");
    assert_eq!(ranges, vec![12..16]);
}

#[test]
fn search_clear_button_empties_the_query() {
    let mut rt = runtime("mobile-search", (390.0, 844.0));
    assert!(rt.find("result:Notes/Rust.md").is_some());
    assert!(has_text(&rt, "2 matches"));
    click(&mut rt, "search-clear");
    assert!(rt.state.query.text.is_empty());
    assert!(rt.find("result:Notes/Rust.md").is_none());
}

#[test]
fn every_scene_renders_its_key_landmarks() {
    for (name, size, key) in [
        ("signin", (390.0, 844.0), "connect"),
        ("signin-es", (390.0, 844.0), "connect"),
        ("mobile-note", (390.0, 844.0), "note-body"),
        ("mobile-note-light", (390.0, 844.0), "note-body"),
        ("mobile-edit", (390.0, 844.0), "editor"),
        ("mobile-files", (390.0, 844.0), "files-body"),
        ("mobile-search", (390.0, 844.0), "search"),
        ("mobile-study", (390.0, 844.0), "start-review"),
        ("mobile-study-card", (390.0, 844.0), "rate-good"),
        ("mobile-study-light", (390.0, 844.0), "rate-easy"),
        ("mobile-menu", (390.0, 844.0), "settings"),
        ("desktop-note", (1280.0, 800.0), "sidebar"),
        ("desktop-study", (1280.0, 800.0), "rate-good"),
    ] {
        let rt = runtime(name, size);
        assert!(rt.find(key).is_some(), "{name} is missing {key}");
    }
}

#[test]
fn the_editor_fills_the_pane_down_to_the_bottom_edge() {
    let rt = runtime("mobile-edit", (390.0, 844.0));
    let [_, y, _, h] = rt.presented("editor-body").expect("editor frame").0;
    assert!(y + h > 844.0 - 40.0, "editor ends at {}", y + h);
}

/// Rests the pointer on `key` past the tooltip delay and returns the tooltip Rune shows.
fn hover_tooltip(rt: &mut Runtime<WebAppState>, key: &str) -> Option<String> {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(2.0);
    rt.frame(2.1);
    rt.help_tooltip().map(|(text, _)| text.to_owned())
}

#[test]
fn icon_buttons_and_tabs_show_localized_tooltips_on_hover() {
    let mut rt = runtime("mobile-note", (390.0, 844.0));
    // `help_regions` lists only macOS's native tooltips, which a custom look turns off; the
    // element tree carries every help text on all hosts.
    assert!(
        rt.help_regions().is_empty(),
        "Rune draws the themed tooltips itself"
    );
    let helps: Vec<String> = rt.elements().into_iter().filter_map(|el| el.help).collect();
    for expected in [
        "Sync now", "Edit", "Settings", "Files", "Note", "Search", "Study",
    ] {
        assert!(
            helps.iter().any(|help| help == expected),
            "{expected} in {helps:?}"
        );
    }
    assert_eq!(hover_tooltip(&mut rt, "sync").as_deref(), Some("Sync now"));
    assert_eq!(
        hover_tooltip(&mut rt, "nav-study").as_deref(),
        Some("Study")
    );

    let mut rt = runtime("mobile-note", (390.0, 844.0));
    rt.update(|s, _| s.spanish = true);
    rt.frame(0.0);
    assert_eq!(
        hover_tooltip(&mut rt, "sync").as_deref(),
        Some("Sincronizar ahora")
    );
    assert_eq!(
        hover_tooltip(&mut rt, "nav-search").as_deref(),
        Some("Buscar")
    );
}

#[test]
fn rating_buttons_name_their_keys_and_skip_names_its_shortcut() {
    let mut rt = runtime("desktop-study", (1280.0, 800.0));
    let good = hover_tooltip(&mut rt, "rate-good").expect("a tooltip on Good");
    assert!(good.starts_with("Good"), "{good}");
    assert!(good.ends_with('3'), "the keycap follows the words: {good}");
    let skip = hover_tooltip(&mut rt, "skip").expect("a tooltip on Skip");
    assert!(skip.ends_with('S'), "{skip}");
}

#[test]
fn controls_draw_no_accent_outline_and_tooltips_wait_for_the_pointer() {
    for (name, size, light) in [
        ("desktop-study", (1280.0, 800.0), false),
        ("mobile-menu", (390.0, 844.0), false),
        ("mobile-study-light", (390.0, 844.0), true),
    ] {
        let mut rt = runtime(name, size);
        rt.frame(2.0);
        assert!(
            rt.help_tooltip().is_none(),
            "{name}: no tooltip without a pointer"
        );
        let accent = Theme::new(light).accent;
        let outlined: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|el| el.border_color == Some(accent))
            .map(|el| el.key)
            .collect();
        assert!(
            outlined.is_empty(),
            "{name}: accent outlines on {outlined:?}"
        );
    }
}

#[test]
fn file_keyboard_navigation_opens_an_unmounted_row() {
    let mut rt = runtime("mobile-files", (390.0, 844.0));
    for i in 1..=160 {
        let path = VaultPath::new(&format!("Wide/File {i:03}.md")).unwrap();
        ready(rt.state.preview.save_note(&path, "# Test\n")).unwrap();
    }
    rt.state.vault = crate::engine::Vault::from_store(&rt.state.preview, demo_now().date());
    rt.update(|_, tx| {
        tx.scroll_into_view_in("files-body", "folder:Wide");
        tx.focus_when_shown("folder:Wide", true);
    });
    rt.frame(1.0 / 60.0);
    assert!(!has_text(&rt, "File 160"));

    // Fold and reopen the folder. End then Up must cross the mounted window.
    click(&mut rt, "folder:Wide");
    assert!(!has_text(&rt, "File 001"));
    click(&mut rt, "folder:Wide");
    assert!(has_text(&rt, "File 001"));
    rt.update(|_, tx| tx.focus("folder:Wide", true));
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::End);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Up);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    rt.update(|_, tx| assert_eq!(tx.focused(), Some("file:Wide/File 160.md")));
    press(&mut rt, Key::Enter);
    rt.key_up(KeyEvent::from(Key::Enter));
    rt.frame(0.0);
    assert_eq!(rt.state.note.as_ref().unwrap().as_str(), "Wide/File 160.md");
}

fn long_note(sections: usize) -> String {
    let mut long = String::from(
        "# Long Note\n\nA synthetic long Markdown note for Margen Web reading latency.\n",
    );
    for i in 1..=sections {
        long.push_str(&format!(
            "\n## Section {i}\n\nLorem ipsum dolor sit amet, consectetur adipiscing elit. Integer posuere erat a ante venenatis dapibus posuere velit aliquet. Cras mattis consectetur purus sit amet fermentum. Donec ullamcorper nulla non metus auctor fringilla. Maecenas sed diam eget risus varius blandit sit amet non magna.\n\n- point {i}.1\n- point {i}.2 with `inline code`\n- point {i}.3 with a [reference](https://example.com/{i})\n\n```rust\nfn section_{i}(value: u32) -> u32 {{\n    value.wrapping_mul({i}).wrapping_add(7)\n}}\n```\n\n| key | value |\n| --- | ---: |\n| alpha | {i} |\n| beta | {} |\n",
            i * 2
        ));
    }
    long
}

#[test]
fn long_notes_window_their_blocks_and_reveal_headings() {
    let mut rt = runtime("mobile-files", (390.0, 844.0));
    let path = VaultPath::new("Notes/Long.md").unwrap();
    ready(rt.state.preview.save_note(&path, &long_note(240))).unwrap();
    rt.state.vault = crate::engine::Vault::from_store(&rt.state.preview, demo_now().date());

    rt.update(|s, tx| s.open(path.clone(), tx));
    rt.frame(0.0);
    assert!(has_text(&rt, "Section 1"));
    assert!(!has_text(&rt, "Section 200"), "only the window mounts");
    assert!(
        rt.elements().len() < 1000,
        "a long note does not mount every block: {}",
        rt.elements().len()
    );

    rt.update(|_, tx| tx.scroll_into_view_in("note-body", "note-md-heading-section-200"));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(has_text(&rt, "Section 200"), "reveal mounts the far row");
    let (rect, _) = rt
        .presented("note-md-heading-section-200")
        .expect("the revealed heading is presented");
    assert!(
        rect[1] >= 0.0 && rect[1] < 844.0,
        "heading is in view: {rect:?}"
    );
    assert!(!has_text(&rt, "Section 240"), "the tail stays unmounted");

    // A changed source must not keep the old parse or the old virtual row keys.
    let changed = long_note(240).replace("## Section 1\n", "## Section One\n");
    ready(rt.state.preview.save_note(&path, &changed)).unwrap();
    rt.state.vault = crate::engine::Vault::from_store(&rt.state.preview, demo_now().date());
    rt.update(|_, tx| tx.scroll_to_instant("note-body", 0.0, 0.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.text.as_deref() == Some("Section One")),
        "the new heading mounted"
    );
    assert!(
        !rt.elements()
            .iter()
            .any(|el| el.text.as_deref() == Some("Section 1")),
        "the old heading is gone"
    );
}

#[test]
fn heading_links_from_another_note_reveal_a_windowed_row() {
    let mut rt = runtime("mobile-files", (390.0, 844.0));
    let long = VaultPath::new("Notes/Long.md").unwrap();
    let source = long_note(240).replace("\n## Section 200\n", "\n> ## Section 200\n");
    ready(rt.state.preview.save_note(&long, &source)).unwrap();
    let linker = VaultPath::new("Notes/Linker.md").unwrap();
    ready(
        rt.state
            .preview
            .save_note(&linker, "[[Notes/Long#Section 200]]\n"),
    )
    .unwrap();
    rt.state.vault = crate::engine::Vault::from_store(&rt.state.preview, demo_now().date());

    rt.update(|s, tx| s.open(linker, tx));
    rt.frame(0.0);
    let link = rt
        .elements()
        .into_iter()
        .find_map(|element| {
            element
                .key
                .filter(|key| key.starts_with("note-md-") && key.ends_with("-link-0"))
        })
        .expect("wikilink");
    click(&mut rt, &link);
    assert_eq!(rt.state.note.as_ref().unwrap().as_str(), "Notes/Long.md");
    assert!(has_text(&rt, "Section 200"));
    let (rect, _) = rt
        .presented("note-md-heading-section-200")
        .expect("the linked heading is presented");
    assert!(
        rect[1] >= 0.0 && rect[1] < 844.0,
        "heading is in view: {rect:?}"
    );
    assert!(!has_text(&rt, "Backlinks"));
}
