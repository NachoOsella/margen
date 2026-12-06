//! Headless tests of the AI panel and the AI settings page. They never touch the real credential
//! file or the network: a test state is not persistent, so effects are accepted by the reducer and
//! recorded, and the worker's events are injected in order through the shell's own queue.

use core_ai::{ModelInfo, SuggestedCardKind, SuggestedFlashcard};
use core_vault::VaultPath;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::{AccountInfo, AiEffect, AiEvent, AuthPhase, RequestPhase};
use crate::notes_ops::test_support::TestVault;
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

fn undo(rt: &mut Runtime<State>) {
    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    });
    rt.frame(0.0);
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

fn cards() -> Vec<SuggestedFlashcard> {
    vec![
        SuggestedFlashcard {
            kind: SuggestedCardKind::SingleLine,
            question: "What is TCP?".into(),
            answer: "A transport protocol".into(),
            markdown: "What is TCP? :: A transport protocol".into(),
        },
        SuggestedFlashcard {
            kind: SuggestedCardKind::Multiline,
            question: "Name the handshake steps".into(),
            answer: "SYN, SYN-ACK, ACK".into(),
            markdown: String::new(),
        },
        SuggestedFlashcard {
            kind: SuggestedCardKind::Cloze,
            question: "TCP opens with a [...] handshake".into(),
            answer: "three-way".into(),
            markdown: "TCP opens with a ==three-way== handshake".into(),
        },
    ]
}

#[test]
fn selected_flashcards_insert_with_the_tag_and_undo_in_one_step() {
    let original = "# Networks\n\nTCP is reliable.";
    let vault = TestVault::new(&[("Networks.md", original)]);
    let mut rt = open(&vault, "Networks.md");
    connect(&mut rt);
    click(&mut rt, "ai:action:flashcards");
    assert!(matches!(last_effect(&rt), AiEffect::SuggestFlashcards(_)));
    inject(
        &mut rt,
        vec![AiEvent::FlashcardsReady(cards()), AiEvent::Finished(Ok(()))],
    );
    assert!(rt.find("ai:proposals").is_some());
    assert!(
        rt.find("ai:add-tag").is_some(),
        "the note lacks #flashcards"
    );
    assert!(has_text(&rt, "Q&A"));
    assert!(has_text(&rt, "Cloze"));
    assert!(has_text(&rt, "Insert 3 cards into note"));

    click(&mut rt, "ai:proposal:1:toggle");
    assert!(!rt.state.ai.ui.proposals[1].selected);
    assert!(has_text(&rt, "Insert 2 cards into note"));
    click(&mut rt, "ai:insert-cards");

    assert_eq!(
        body(&rt),
        "# Networks\n\nTCP is reliable.\n\n#flashcards\n\nWhat is TCP? :: A transport protocol\n\nTCP opens with a ==three-way== handshake\n"
    );
    assert!(rt.state.ai.ui.proposals.is_empty(), "proposals collapse");
    assert!(rt.find("ai:notice").is_some());
    let source = rt.state.active_editor().unwrap().source();
    let extracted = core_study::extract(&source, &VaultPath::new("Networks.md").unwrap());
    assert_eq!(extracted.len(), 2, "Study mode parses the inserted cards");

    undo(&mut rt);
    assert_eq!(body(&rt), original, "one Ctrl+Z removes the whole insert");
}

#[test]
fn a_tagged_note_keeps_a_single_flashcards_tag() {
    let original = "#flashcards\n\nUDP :: Datagrams\n";
    let vault = TestVault::new(&[("Cards.md", original)]);
    let mut rt = open(&vault, "Cards.md");
    connect(&mut rt);
    click(&mut rt, "ai:action:flashcards");
    inject(
        &mut rt,
        vec![AiEvent::FlashcardsReady(cards()), AiEvent::Finished(Ok(()))],
    );
    assert!(rt.find("ai:add-tag").is_none());
    click(&mut rt, "ai:insert-cards");
    let body = body(&rt);
    assert_eq!(body.matches("#flashcards").count(), 1);
    assert!(body.starts_with(original));
    assert!(body.contains("\n\nName the handshake steps\n?\nSYN, SYN-ACK, ACK\n\n"));
    let extracted = core_study::extract(
        &rt.state.active_editor().unwrap().source(),
        &VaultPath::new("Cards.md").unwrap(),
    );
    assert_eq!(extracted.len(), 4);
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
