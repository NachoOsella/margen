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
    let mut rt = runtime("signin", TALL);
    assert!(
        rt.find("connect").is_none(),
        "the token form starts collapsed"
    );
    click(&mut rt, "token-toggle");
    assert!(has_text(&rt, "Scan the pairing QR"));
    click(&mut rt, "connect");
    assert!(has_text(&rt, "Enter a repository, branch, and token."));
    click(&mut rt, "language");
    assert!(has_text(&rt, "Conectar con token"));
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
    click(&mut rt, "token-toggle");
    rt.update(|_, tx| tx.focus("token", false));
    rt.frame(0.0);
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
    // A cache without a session is not adopted by a new pairing: it starts from a clean vault.
    assert!(
        ready(rt.state.preview.cache.get_file("Example.md"))
            .unwrap()
            .is_none()
    );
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
        ("signin", (390.0, 844.0), "oauth-sign-in"),
        ("signin-es", (390.0, 844.0), "oauth-sign-in"),
        ("signin-repos", (390.0, 844.0), "repo-search"),
        ("signin-repos-es", (390.0, 844.0), "create-repo-toggle"),
        ("signin-review", (390.0, 844.0), "oauth-connect"),
        (
            "desktop-signin-repos",
            (1280.0, 800.0),
            "repo:demo-user/notes",
        ),
        ("mobile-expired", (390.0, 844.0), "reconnect-oauth"),
        ("mobile-legacy", (390.0, 844.0), "migration-notice"),
        ("mobile-menu-oauth", (390.0, 844.0), "sign-out-revoke"),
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

/// Sign-in flows are taller than a phone screen; a tall viewport keeps every control on it.
const TALL: (f32, f32) = (390.0, 1600.0);

fn queue_offline_edit(rt: &mut Runtime<WebAppState>) -> (VaultPath, String) {
    let path = VaultPath::new("Welcome.md").unwrap();
    let source = "# Offline change\n\nThis edit has not reached GitHub.\n".to_owned();
    ready(rt.state.preview.save_note(&path, &source)).unwrap();
    rt.update(|state, _| {
        state.sync_status = crate::engine::SyncStatus::from_store(&state.preview);
    });
    rt.frame(0.0);
    (path, source)
}

#[test]
fn default_sign_in_offers_github_with_a_scope_disclosure_and_a_token_fallback() {
    let mut rt = runtime("signin", TALL);
    assert!(rt.find("oauth-sign-in").is_some());
    assert!(has_text(&rt, "Sign in with GitHub"));
    assert!(rt.find("oauth-disclosure").is_some());
    assert!(has_text(&rt, "GitHub asks for the repo scope"));
    assert!(has_text(&rt, "private ones included"));
    assert!(has_text(
        &rt,
        "Your GitHub token never reaches this browser"
    ));
    assert!(rt.find("token-toggle").is_some());
    assert!(rt.find("token").is_none(), "the token form is secondary");

    click(&mut rt, "token-toggle");
    assert!(rt.find("token").is_some());
    assert!(rt.find("create-token").is_some());
    click(&mut rt, "token-toggle");
    assert!(rt.find("token").is_none());

    click(&mut rt, "oauth-sign-in");
    let url = rt
        .state
        .auth
        .redirect
        .clone()
        .expect("sign-in leaves for GitHub");
    assert!(url.starts_with("https://github.com/login/oauth/authorize?"));
    assert!(!url.contains("token"));
    assert!(rt.find("redirecting").is_some());

    let mut rt = runtime("signin-es", TALL);
    assert!(has_text(&rt, "Iniciar sesión con GitHub"));
    assert!(has_text(&rt, "GitHub pedirá el permiso repo"));
    click(&mut rt, "token-toggle");
    assert!(has_text(&rt, "Conectar con token"));
}

#[test]
fn an_address_without_the_session_service_falls_back_to_the_token_form() {
    let mut rt = runtime("signin", (390.0, 844.0));
    rt.state.service.state.borrow_mut().unavailable = true;
    rt.update(|state, tx| state.check_session(tx));
    rt.frame(0.0);
    assert!(rt.find("oauth-sign-in").is_none());
    assert!(rt.find("oauth-unavailable").is_some());
    assert!(rt.find("token").is_some(), "the token form opens by itself");
}

#[test]
fn signed_in_accounts_pick_a_private_repository_and_review_before_linking() {
    let mut rt = runtime("signin-repos", TALL);
    assert!(!rt.state.connected);
    assert!(rt.find("oauth-account").is_some());
    assert!(has_text(&rt, "@demo-user"));
    assert!(rt.find("oauth-switch-account").is_some());
    assert!(rt.find("repo-search").is_some());
    assert!(rt.find("repo:demo-user/notes").is_some());
    assert!(rt.find("read-only:demo-user/team-handbook").is_some());
    assert!(has_text(&rt, "4 public and 1 archived are hidden"));
    assert!(rt.find("create-repo-toggle").is_some());
    assert!(
        rt.find("oauth-branch").is_none(),
        "the branch hides under Advanced"
    );

    // Nothing is selected, so there is nothing to review.
    click(&mut rt, "oauth-review");
    assert!(!rt.state.auth.review);

    // Live search over the private list.
    click(&mut rt, "repo-search");
    type_text(&mut rt, "study");
    assert!(rt.find("repo:demo-user/study-vault").is_some());
    assert!(rt.find("repo:demo-user/notes").is_none());
    rt.update(|state, _| state.auth.filter.clear());
    rt.frame(0.0);

    // A read-only repository cannot be chosen.
    click(&mut rt, "repo:demo-user/team-handbook");
    assert!(rt.state.auth.selected.is_none());

    // The branch follows the repository's default branch, not `main`.
    click(&mut rt, "repo:demo-user/notes");
    assert_eq!(rt.state.auth.branch.text, "trunk");
    click(&mut rt, "advanced-toggle");
    assert!(rt.find("oauth-branch").is_some());

    click(&mut rt, "oauth-review");
    assert!(rt.state.auth.review);
    assert!(rt.find("oauth-review-step").is_some());
    assert!(has_text(&rt, "demo-user/notes"));
    assert!(has_text(&rt, "trunk"));
    assert!(has_text(&rt, "@demo-user"));
    assert!(
        rt.state.service.state.borrow().bound.is_none(),
        "the review step links nothing"
    );

    click(&mut rt, "oauth-back");
    assert!(rt.find("repo-search").is_some());
    click(&mut rt, "oauth-review");
    click(&mut rt, "oauth-connect");
    assert!(rt.state.connected);
    assert!(rt.find("workspace").is_some());
    assert_eq!(
        rt.state.service.state.borrow().bound,
        Some(("demo-user/notes".to_owned(), "trunk".to_owned()))
    );
    let session = rt.state.preview.session.as_ref().unwrap();
    assert!(session.is_oauth());
    assert_eq!(session.branch, "trunk");
    let stored = ready(rt.state.preview.cache.get_meta(SESSION_META_KEY))
        .unwrap()
        .unwrap();
    let stored = String::from_utf8(stored).unwrap();
    assert!(!stored.contains("token"), "no GitHub credential is cached");
}

#[test]
fn creating_a_private_repository_selects_it() {
    let mut rt = runtime("signin-repos", TALL);
    click(&mut rt, "create-repo-toggle");
    assert!(rt.find("create-repo-drawer").is_some());

    click(&mut rt, "new-repo-name");
    type_text(&mut rt, "bad name");
    click(&mut rt, "create-repo");
    assert!(rt.state.issue == Some(crate::engine::Issue::RepoName));
    assert!(rt.state.service.state.borrow().created.is_empty());

    rt.update(|state, _| state.auth.new_name = rune::TextEdit::new("notes"));
    click(&mut rt, "create-repo");
    assert!(rt.state.issue == Some(crate::engine::Issue::RepoExists));
    assert!(has_text(&rt, "already exists"));

    rt.update(|state, _| state.auth.new_name = rune::TextEdit::new("margen-vault"));
    click(&mut rt, "new-repo-description");
    type_text(&mut rt, "Synthetic vault");
    click(&mut rt, "create-repo");
    assert!(rt.state.issue.is_none());
    assert_eq!(
        rt.state.service.state.borrow().created,
        vec!["margen-vault".to_owned()]
    );
    assert_eq!(
        rt.state
            .auth
            .selected
            .as_ref()
            .map(|r| r.full_name.as_str()),
        Some("demo-user/margen-vault")
    );
    assert_eq!(rt.state.auth.branch.text, "main");
    assert!(rt.find("create-repo-drawer").is_none());
    assert!(rt.find("repo:demo-user/margen-vault").is_some());
}

#[test]
fn session_expiry_offers_reconnect_and_keeps_notes_and_reviews() {
    let mut rt = runtime("mobile-expired", (390.0, 844.0));
    assert!(rt.state.expired);
    assert!(rt.state.connected, "expiry is not a sign-out");
    assert!(rt.find("session-expired").is_some());
    assert!(rt.find("reconnect-oauth").is_some());
    assert!(has_text(&rt, "Your GitHub session expired."));
    assert!(has_text(
        &rt,
        "Pending edits and reviews are safe on this device."
    ));
    assert!(has_text(&rt, "Reconnect to sync"));
    assert!(rt.find("migration-notice").is_none());
    let pending = rt.state.preview.dirty_paths().clone();
    assert!(pending.contains("Welcome.md"));
    assert!(
        pending.iter().any(|p| p.starts_with(".app/study/")),
        "a review is queued too"
    );
    assert!(rt.state.sync_status.reviews > 0);
    assert!(
        ready(rt.state.preview.cache.get_file("Welcome.md"))
            .unwrap()
            .is_some()
    );
    let target = rt.state.preview.meta.sync_state.target().cloned();

    click(&mut rt, "reconnect-oauth");
    assert!(
        rt.state
            .auth
            .redirect
            .as_deref()
            .is_some_and(|url| url.starts_with("https://github.com/login/oauth/authorize"))
    );
    assert!(rt.state.connected);
    assert_eq!(rt.state.preview.dirty_paths(), &pending);

    // Back from GitHub with a fresh cookie that is not bound to a repository yet.
    {
        let mut service = rt.state.service.state.borrow_mut();
        service.expired = false;
        service.bound = None;
    }
    rt.state.preview.meta.etag = Some("\"fixture\"".to_owned());
    rt.update(|state, tx| state.dispatch(Command::Reconnect, tx));
    rt.frame(0.0);
    assert!(!rt.state.expired);
    assert!(rt.find("session-expired").is_none());
    assert_eq!(
        rt.state.service.state.borrow().bound,
        Some(("demo/vault".to_owned(), "main".to_owned())),
        "the same target is bound again"
    );
    assert_eq!(
        rt.state.preview.meta.sync_state.target().cloned(),
        target,
        "the sync baseline is kept"
    );
    assert!(
        pending
            .iter()
            .all(|p| rt.state.preview.dirty_paths().contains(p)),
        "the queue survives until it is pushed"
    );
}

#[test]
fn switching_with_pending_work_warns_instead_of_redirecting_edits() {
    let mut rt = runtime("mobile-menu-oauth", (390.0, 844.0));
    queue_offline_edit(&mut rt);

    click(&mut rt, "change-repo");
    assert!(rt.find("switch-guard").is_some());
    assert!(!rt.state.auth.choosing);
    assert!(has_text(&rt, "never sent to a different repository"));
    click(&mut rt, "switch-cancel");
    assert!(rt.find("switch-guard").is_none());

    click(&mut rt, "switch-account");
    assert!(rt.find("switch-guard").is_some());
    assert!(rt.state.service.state.borrow().logouts.is_empty());
    assert!(rt.state.auth.redirect.is_none());
    assert!(rt.state.connected);
    click(&mut rt, "switch-sync");
    assert!(rt.find("switch-guard").is_none());

    // The engine refuses a different target too, whatever the UI does.
    let other = core_github::Repo::parse("demo-user/notes").unwrap();
    rt.update(|state, tx| {
        state.dispatch(
            Command::OpenOAuth {
                repo: other,
                branch: "trunk".to_owned(),
            },
            tx,
        )
    });
    rt.frame(0.0);
    assert!(rt.state.issue == Some(crate::engine::Issue::TargetPending));
    assert_eq!(
        rt.state.preview.session.as_ref().unwrap().repo_slug,
        "demo/vault"
    );
    assert!(rt.state.preview.dirty_paths().contains("Welcome.md"));
}

#[test]
fn changing_repository_without_pending_work_opens_the_picker() {
    let mut rt = runtime("mobile-menu-oauth", (390.0, 844.0));
    click(&mut rt, "change-repo");
    assert!(rt.state.auth.choosing);
    assert!(rt.find("repo-search").is_some());
    assert!(rt.find("oauth-cancel").is_some());
    assert!(rt.find("workspace").is_none());
    press(&mut rt, Key::Escape);
    assert!(!rt.state.auth.choosing);
    assert!(rt.find("workspace").is_some());
}

#[test]
fn sign_out_and_revoke_send_the_right_flag() {
    let mut rt = runtime("mobile-menu-oauth", (390.0, 844.0));
    assert!(has_text(&rt, "@demo-user"));
    click(&mut rt, "sign-out");
    assert!(!rt.state.connected);
    assert_eq!(rt.state.service.state.borrow().logouts, vec![false]);
    assert!(
        ready(rt.state.preview.cache.get_meta(SESSION_META_KEY))
            .unwrap()
            .is_none()
    );

    let mut rt = runtime("mobile-menu-oauth", (390.0, 844.0));
    click(&mut rt, "sign-out-revoke");
    assert!(!rt.state.connected);
    assert_eq!(rt.state.service.state.borrow().logouts, vec![true]);

    // Pending work keeps the confirmation gate for both.
    let mut rt = runtime("mobile-menu-oauth", (390.0, 844.0));
    let (path, source) = queue_offline_edit(&mut rt);
    click(&mut rt, "sign-out-revoke");
    assert!(rt.state.connected);
    assert!(rt.state.service.state.borrow().logouts.is_empty());
    assert_eq!(
        ready(rt.state.preview.cache.get_file(path.as_str()))
            .unwrap()
            .as_deref(),
        Some(source.as_bytes())
    );
    click(&mut rt, "discard-sign-out-revoke");
    assert!(!rt.state.connected);
    assert_eq!(rt.state.service.state.borrow().logouts, vec![true]);
}

#[test]
fn token_vaults_have_no_revoke_option() {
    let mut rt = runtime("mobile-menu", (390.0, 844.0));
    assert!(rt.find("sign-out").is_some());
    assert!(rt.find("sign-out-revoke").is_none());
    assert!(rt.find("change-repo").is_none());
    click(&mut rt, "sign-out");
    assert!(rt.state.service.state.borrow().logouts.is_empty());
}

#[test]
fn the_legacy_token_route_warns_before_migrating_with_pending_work() {
    let mut rt = runtime("mobile-legacy", (390.0, 844.0));
    assert!(rt.find("migration-notice").is_some());
    assert!(has_text(&rt, "Sync before moving to GitHub sign-in"));
    assert!(has_text(
        &rt,
        "Your token is never copied to the new address."
    ));
    assert!(has_text(&rt, "unsynced edit and reviews"));
    assert!(rt.find("migration-sync").is_some());

    // On the new address, a token vault has nowhere to migrate to.
    rt.update(|state, _| state.auth.service = crate::oauth::Service::Available);
    rt.frame(0.0);
    assert!(rt.find("migration-notice").is_none());

    // Nothing pending, nothing to warn about.
    let rt = runtime("mobile-note", (390.0, 844.0));
    assert!(rt.find("migration-notice").is_none());

    let mut rt = runtime("mobile-legacy", (390.0, 844.0));
    rt.update(|state, _| state.spanish = true);
    rt.frame(0.0);
    assert!(has_text(
        &rt,
        "Sincroniza antes de pasar al inicio de sesión con GitHub"
    ));
}
