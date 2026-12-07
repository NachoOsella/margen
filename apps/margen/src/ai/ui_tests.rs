//! Headless tests of the AI panel and the AI settings page. They never touch the real credential
//! file or the network: a test state is not persistent, so effects are accepted by the reducer and
//! recorded, and the worker's events are injected in order through the shell's own queue.

use core_ai::{ModelInfo, SuggestedCardKind, SuggestedFlashcard};
use core_vault::VaultPath;
use rune::{Env, Runtime};

use super::{AccountInfo, AiEffect, AiEvent, AuthPhase, RequestPhase};
use crate::notes_ops::test_support::{TestVault, settle};
use crate::settings::Page;
use crate::{State, commands, on_key, poll, view};

fn open(vault: &TestVault, note: &str) -> Runtime<State> {
    crate::i18n::set(core_config::Language::En);
    let mut state = State::open(vec![vault.path().to_path_buf()], true);
    state.open_sync(note).unwrap();
    let mut rt = Runtime::new(state, view, (1400.0, 900.0), Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

fn frame(rt: &mut Runtime<State>) {
    rt.update(|state, tx| {
        state.poll_ai(tx);
    });
    rt.frame(0.0);
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

fn command(rt: &mut Runtime<State>, id: &str) {
    rt.update(|state, tx| commands::run(state, id, tx));
    rt.frame(0.0);
}

fn inject(rt: &mut Runtime<State>, events: Vec<AiEvent>) {
    for event in events {
        rt.state.ai.inject(event);
    }
    frame(rt);
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|element| element.text.clone())
        .collect()
}

fn has_text(rt: &Runtime<State>, needle: &str) -> bool {
    texts(rt).iter().any(|text| text.contains(needle))
}

fn models() -> Vec<ModelInfo> {
    vec![
        ModelInfo {
            id: "gpt-a".into(),
            label: "GPT A".into(),
            visibility: None,
        },
        ModelInfo {
            id: "gpt-b".into(),
            label: "GPT B".into(),
            visibility: None,
        },
    ]
}

fn account() -> AccountInfo {
    AccountInfo {
        email: Some("ada@example.test".into()),
        name: Some("Ada".into()),
    }
}

/// Finishes a browser sign-in the way the worker reports it.
fn finish_sign_in(rt: &mut Runtime<State>) {
    inject(
        rt,
        vec![
            AiEvent::AuthUrlReady("https://auth.example.test/authorize?state=x".into()),
            AiEvent::ExchangingCode,
            AiEvent::AccountConnected(account()),
            AiEvent::ModelsReady(models()),
            AiEvent::Finished(Ok(())),
        ],
    );
}

fn connect(rt: &mut Runtime<State>) {
    command(rt, core_config::commands::OPEN_AI);
    click(rt, "ai:sign-in");
    finish_sign_in(rt);
    assert_eq!(rt.state.ai.ui.auth_phase, AuthPhase::Ready);
}

fn last_effect(rt: &Runtime<State>) -> &AiEffect {
    rt.state
        .ai
        .dispatched
        .last()
        .expect("an effect was dispatched")
}

fn body(rt: &Runtime<State>) -> String {
    rt.state.active_editor().unwrap().body().to_owned()
}

#[test]
fn the_settings_page_signs_in_with_one_click_and_picks_a_model() {
    let vault = TestVault::new(&[("Note.md", "# Note\n\nBody.\n")]);
    let mut rt = open(&vault, "Note.md");
    assert!(
        rt.state.ai.dispatched.is_empty(),
        "tests never load credentials"
    );
    rt.update(|state, tx| {
        state.open_settings(tx);
        state.select_page(Page::Ai, tx);
    });
    rt.frame(0.0);
    assert!(rt.find("settings:page:ai").is_some());
    assert!(rt.find("settings:ai:sign-in").is_some());
    assert!(rt.find("settings:ai:privacy").is_some());
    assert!(has_text(&rt, "store: false"));
    assert!(has_text(&rt, ".app/local/ai-log.jsonl"));

    assert!(!rt.state.settings.config.ai.enabled);
    click(&mut rt, "settings:toggle:ai-enabled");
    assert!(rt.state.settings.config.ai.enabled);
    click(&mut rt, "settings:toggle:ai-enabled");
    assert!(!rt.state.settings.config.ai.enabled);

    // One click turns AI on and starts the browser flow.
    click(&mut rt, "settings:ai:sign-in");
    assert!(rt.state.settings.config.ai.enabled);
    assert_eq!(rt.state.ai.ui.auth_phase, AuthPhase::Starting);
    assert!(matches!(
        last_effect(&rt),
        AiEffect::StartOAuth { lang_es: false }
    ));

    inject(
        &mut rt,
        vec![AiEvent::AuthUrlReady(
            "https://auth.example.test/authorize?state=x".into(),
        )],
    );
    assert_eq!(rt.state.ai.ui.auth_phase, AuthPhase::WaitingForBrowser);
    assert!(rt.state.ai.last_auth_url.is_some());
    assert!(rt.find("settings:ai:reopen").is_some());
    assert!(rt.find("settings:ai:cancel").is_some());
    assert!(has_text(&rt, "Finish signing in in your browser"));

    inject(
        &mut rt,
        vec![
            AiEvent::AccountConnected(account()),
            AiEvent::ModelsReady(models()),
            AiEvent::Finished(Ok(())),
        ],
    );
    assert_eq!(rt.state.ai.ui.auth_phase, AuthPhase::Ready);
    assert!(rt.state.ai.last_auth_url.is_none());
    assert!(rt.find("settings:ai:connected").is_some());
    assert!(rt.find("settings:ai:sign-out").is_some());
    assert!(has_text(&rt, "Signed in as Ada"));
    assert_eq!(
        rt.state.settings.config.ai.model, "gpt-a",
        "the first model is selected so chat works right away"
    );

    click(&mut rt, "settings:dropdown:ai-model");
    assert!(rt.find("settings:dropdown:ai-model:menu").is_some());
    click(&mut rt, "settings:dropdown:ai-model:option:1");
    assert_eq!(rt.state.settings.config.ai.model, "gpt-b");

    click(&mut rt, "settings:ai:sign-out");
    assert!(matches!(last_effect(&rt), AiEffect::SignOut));
    inject(&mut rt, vec![AiEvent::SignedOut, AiEvent::Finished(Ok(()))]);
    assert_eq!(rt.state.ai.ui.auth_phase, AuthPhase::SignedOut);
    assert!(rt.find("settings:ai:sign-in").is_some());
}

#[test]
fn the_ai_tab_walks_from_sign_in_to_a_ready_composer() {
    let vault = TestVault::new(&[("Note.md", "# Note\n\nBody.\n")]);
    let mut rt = open(&vault, "Note.md");
    command(&mut rt, core_config::commands::OPEN_AI);
    assert!(rt.state.right.open);
    assert_eq!(rt.state.right.view, crate::rightpanel::View::Ai);
    assert!(rt.find("right-tab-ai").is_some());
    assert!(rt.find("ai:sign-in").is_some());
    assert_eq!(rt.presented_focus_key(), Some("ai:sign-in"));

    click(&mut rt, "ai:sign-in");
    assert!(rt.find("ai:waiting").is_some());
    inject(
        &mut rt,
        vec![AiEvent::AuthUrlReady(
            "https://auth.example.test/authorize?state=x".into(),
        )],
    );
    assert!(rt.find("ai:reopen").is_some());
    assert!(has_text(&rt, "Finish signing in in your browser"));

    // Cancel returns to the sign-in card; nothing was connected.
    click(&mut rt, "ai:cancel");
    assert_eq!(rt.state.ai.ui.auth_phase, AuthPhase::SignedOut);
    assert!(rt.find("ai:sign-in").is_some());

    click(&mut rt, "ai:sign-in");
    finish_sign_in(&mut rt);
    assert!(rt.find("ai:waiting").is_none());
    assert!(rt.find("ai:prompt").is_some());
    assert!(rt.find("ai:context").is_some());
    for action in ["summarize", "explain", "improve", "flashcards"] {
        assert!(
            rt.find(&format!("ai:action:{action}")).is_some(),
            "{action}"
        );
    }
    assert!(has_text(&rt, "GPT A"), "the header names the model");

    // The command opens the panel on the composer once connected.
    rt.update(|state, tx| state.set_right_open(false, tx));
    rt.frame(0.0);
    command(&mut rt, core_config::commands::OPEN_AI);
    rt.frame(0.0);
    assert_eq!(rt.presented_focus_key(), Some("ai:prompt"));

    // Spanish labels.
    rt.update(|state, _| state.settings.config.general.language = core_config::Language::Es);
    rt.frame(0.0);
    assert!(has_text(&rt, "Resumir"));
    assert!(has_text(&rt, "Tarjetas"));
    let title = rt
        .state
        .commands
        .iter()
        .find(|command| command.id == core_config::commands::OPEN_AI)
        .unwrap()
        .title();
    assert_eq!(title, "IA: Abrir asistente");
    crate::i18n::set(core_config::Language::En);
}

#[test]
fn the_context_bar_discloses_the_note_or_the_selection() {
    let source = "# Note\n\nTCP is a reliable transport protocol.\n";
    let vault = TestVault::new(&[("Note.md", source)]);
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    let chars = rt.state.active_editor().unwrap().source().chars().count();
    assert!(has_text(&rt, &format!("Note · {chars} chars")));
    assert!(has_text(&rt, "Note"), "the note name is shown");

    rt.update(|state, _| {
        state
            .active_tab_mut()
            .unwrap()
            .editor
            .text
            .set_selection(8, 11);
    });
    rt.frame(0.0);
    assert!(has_text(&rt, "Selection · 3 chars"));

    click(&mut rt, "ai:context-toggle");
    assert!(!rt.state.ai.include_note_context);
    assert!(has_text(&rt, "No note context will be sent"));
    // Quick actions need the note, so they wait for the context to be included again.
    click(&mut rt, "ai:action:summarize");
    assert!(
        !rt.state
            .ai
            .dispatched
            .iter()
            .any(|effect| matches!(effect, AiEffect::RunQuickAction { .. }))
    );
    click(&mut rt, "ai:context-toggle");
    click(&mut rt, "ai:action:summarize");
    match last_effect(&rt) {
        AiEffect::RunQuickAction { input, .. } => {
            let context = input.context.as_ref().expect("disclosed context");
            assert_eq!(context.path, "Note.md");
            assert!(context.used_selection);
            assert_eq!(input.request.model, "gpt-a");
        }
        _ => panic!("a quick action was dispatched"),
    }
}

#[test]
fn a_streamed_answer_renders_and_inserts_into_the_note() {
    let vault = TestVault::new(&[("Note.md", "# Note\n\nBody.\n")]);
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    rt.update(|state, _| state.ai.prompt.replace_text("What is TCP?"));
    rt.frame(0.0);
    click(&mut rt, "ai:send");
    match last_effect(&rt) {
        AiEffect::SendChat(input) => {
            assert_eq!(input.request.model, "gpt-a");
            assert_eq!(input.context.as_ref().unwrap().path, "Note.md");
            assert_eq!(
                input.request.messages.last().unwrap().content,
                "What is TCP?"
            );
        }
        _ => panic!("a chat request was dispatched"),
    }
    assert!(rt.state.ai.prompt.text.is_empty(), "the composer clears");
    assert!(rt.find("ai:stop").is_some());

    inject(&mut rt, vec![AiEvent::Delta("TCP is ".into())]);
    assert_eq!(rt.state.ai.ui.request_phase, RequestPhase::Streaming);
    assert!(has_text(&rt, "TCP is"));
    inject(
        &mut rt,
        vec![
            AiEvent::Delta("a protocol.".into()),
            AiEvent::Completed {
                full_text: "TCP is a protocol.".into(),
            },
            AiEvent::Finished(Ok(())),
        ],
    );
    assert_eq!(rt.state.ai.ui.request_phase, RequestPhase::Completed);
    assert!(has_text(&rt, "TCP is a protocol."));
    assert!(has_text(&rt, "What is TCP?"));
    assert!(rt.find("ai:stop").is_none());
    assert!(rt.find("ai:send").is_some());

    click(&mut rt, "ai:turn:0:insert");
    assert_eq!(body(&rt), "# Note\n\nBody.\n\nTCP is a protocol.\n");
    assert!(rt.state.active_editor().unwrap().dirty);

    // A failed request shows a friendly, detail-free banner with a reconnect for auth errors.
    rt.update(|state, _| state.ai.prompt.replace_text("Again"));
    rt.frame(0.0);
    click(&mut rt, "ai:send");
    inject(
        &mut rt,
        vec![AiEvent::Finished(Err(core_ai::AiError::Unauthorized))],
    );
    assert!(rt.find("ai:error").is_some());
    assert!(rt.find("ai:reconnect").is_some());
}

fn card(source: &str, question: &str, answer: &str) -> (VaultPath, SuggestedFlashcard) {
    (
        VaultPath::new(source).unwrap(),
        SuggestedFlashcard {
            kind: SuggestedCardKind::SingleLine,
            question: question.into(),
            answer: answer.into(),
            markdown: String::new(),
        },
    )
}

#[test]
fn folder_and_note_suggestions_save_to_the_same_file_with_source_links() {
    const ROOT_NOTE: &str = "Bio/Fotosíntesis.md";
    const NESTED_NOTE: &str = "Bio/Unidad 2/Cell [2].md";
    const MANUAL_NOTE: &str = "Manual.md";
    let original = "# Fotosíntesis\n\nLas plantas convierten luz en energía.\n";
    let manual = "#flashcards\n\nManual :: Sin cambios\n";
    let vault = TestVault::new(&[
        (ROOT_NOTE, original),
        (NESTED_NOTE, "Cells have membranes."),
        (MANUAL_NOTE, manual),
    ]);
    let mut rt = open(&vault, ROOT_NOTE);
    connect(&mut rt);
    rt.update(|state, _| {
        state.notes.menu = Some(crate::notes_ops::Menu {
            path: "Bio".into(),
            is_dir: true,
            x: 40.0,
            y: 100.0,
        });
    });
    rt.frame(0.0);
    let before = rt.state.ai.dispatched.len();
    click(&mut rt, "notes-menu:folder-flashcards");
    assert_eq!(
        rt.state.ai.dispatched.len(),
        before,
        "the menu does not send notes"
    );
    assert!(has_text(&rt, "one note at a time"));
    assert_eq!(rt.presented_focus_key(), Some("ai:folder-instructions"));
    rt.update(|state, _| {
        state
            .ai
            .folder_draft
            .as_mut()
            .unwrap()
            .instructions
            .replace_text("Priorizá definiciones.")
    });
    rt.frame(0.0);
    click(&mut rt, "ai:folder-generate");
    let AiEffect::SuggestFolderFlashcards(input) = last_effect(&rt) else {
        panic!("expected a folder request");
    };
    assert_eq!(input.instructions, "Priorizá definiciones.");
    assert_eq!(
        input
            .batches()
            .map(|(path, _)| path.as_str())
            .collect::<Vec<_>>(),
        [ROOT_NOTE, NESTED_NOTE]
    );
    assert!(rt.find("ai:folder-stop").is_some());

    let central_path = vault.path().join(super::cards::PATH);
    inject(
        &mut rt,
        vec![
            AiEvent::FlashcardsReady(vec![
                card(ROOT_NOTE, "¿Qué usa la planta?", "Luz"),
                card(ROOT_NOTE, "Descartar esta", "No guardar"),
                card(NESTED_NOTE, "What surrounds a cell?", "A membrane"),
            ]),
            AiEvent::Finished(Ok(())),
        ],
    );
    assert!(!central_path.exists(), "nothing is written before approval");
    click(&mut rt, "ai:proposal:1:toggle");
    click(&mut rt, "ai:save-cards");
    settle(&mut rt);
    let first = std::fs::read_to_string(&central_path).unwrap();
    assert!(first.contains("## [[Bio/Fotosíntesis.md]]"));
    assert!(first.contains("## [[Bio/Unidad 2/Cell [2].md]]"));
    assert!(first.contains("¿Qué usa la planta? :: Luz"));
    assert!(!first.contains("Descartar esta"));
    assert_eq!(
        rt.state
            .index()
            .backlinks(&VaultPath::new(ROOT_NOTE).unwrap())
            .len(),
        1
    );
    assert_eq!(
        rt.state
            .index()
            .backlinks(&VaultPath::new(NESTED_NOTE).unwrap())
            .len(),
        1
    );

    click(&mut rt, "ai:action:flashcards");
    assert!(matches!(last_effect(&rt), AiEffect::SuggestFlashcards(_)));
    inject(
        &mut rt,
        vec![
            AiEvent::FlashcardsReady(vec![card(ROOT_NOTE, "¿Qué produce?", "Energía")]),
            AiEvent::Finished(Ok(())),
        ],
    );
    click(&mut rt, "ai:save-cards");
    settle(&mut rt);
    let final_markdown = std::fs::read_to_string(central_path).unwrap();
    assert!(final_markdown.starts_with(&first));
    assert_eq!(final_markdown.matches("#flashcards").count(), 1);
    let extracted = core_study::extract(
        &final_markdown,
        &VaultPath::new(super::cards::PATH).unwrap(),
    );
    assert_eq!(extracted.len(), 3, "Study mode parses all saved cards");
    assert_eq!(body(&rt), original);
    assert_eq!(
        std::fs::read_to_string(vault.path().join(ROOT_NOTE)).unwrap(),
        original
    );
    assert_eq!(
        std::fs::read_to_string(vault.path().join(MANUAL_NOTE)).unwrap(),
        manual
    );
}

#[test]
fn an_unrelated_note_at_the_central_path_is_not_overwritten() {
    let existing = "# A manually written note\n";
    let vault = TestVault::new(&[("Note.md", "Source text"), (super::cards::PATH, existing)]);
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    click(&mut rt, "ai:action:flashcards");
    inject(
        &mut rt,
        vec![
            AiEvent::FlashcardsReady(vec![card("Note.md", "Question", "Answer")]),
            AiEvent::Finished(Ok(())),
        ],
    );
    rt.update(|state, _| state.settings.config.general.language = core_config::Language::Es);
    rt.frame(0.0);
    click(&mut rt, "ai:save-cards");
    settle(&mut rt);
    assert!(has_text(&rt, "Ya existe un archivo AI Flashcards.md"));
    assert_eq!(
        rt.state.ai.ui.proposals.len(),
        1,
        "the user can retry after renaming the file"
    );
    assert_eq!(
        std::fs::read_to_string(vault.path().join(super::cards::PATH)).unwrap(),
        existing
    );
}

#[test]
fn the_suggest_command_opens_the_sign_in_card_when_signed_out() {
    let vault = TestVault::new(&[("Note.md", "# Note\n")]);
    let mut rt = open(&vault, "Note.md");
    command(&mut rt, core_config::commands::AI_SUGGEST_FLASHCARDS);
    assert_eq!(rt.state.right.view, crate::rightpanel::View::Ai);
    assert!(rt.find("ai:sign-in").is_some());
    assert!(rt.state.ai.dispatched.is_empty());
}
