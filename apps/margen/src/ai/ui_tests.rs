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
    // Ask mode sends a plain streamed answer; Agent mode (the default) is covered below.
    rt.update(|state, _| {
        state.ai_set_mode(core_config::AiMode::Ask);
        state.ai.prompt.replace_text("What is TCP?");
    });
    rt.frame(0.0);
    click(&mut rt, "ai:send");
    match last_effect(&rt) {
        AiEffect::SendChat(input) => {
            assert_eq!(input.request.model, "gpt-a");
            assert_eq!(input.context.as_ref().unwrap().path, "Note.md");
            // The note travels inside this turn's user message only, fenced as reference.
            let sent = &input.request.messages.last().unwrap().content;
            assert!(sent.starts_with("<context>"), "{sent}");
            assert!(sent.contains("Note: Note (Note.md)"));
            assert!(sent.ends_with("What is TCP?"));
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
    click(&mut rt, "notes-menu:ai-folder-flashcards");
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
    click(&mut rt, "ai:proposals:card:1:toggle");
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

// ---------------------------------------------------------------------------------------------
// The overhauled panel: header controls, rich answers, agent turns and the composer
// ---------------------------------------------------------------------------------------------

use core_ai::{
    CreateNoteProposal, EditNoteProposal, GradeLevel, QuizQuestionProposal, StudentGradeProposal,
};
use core_config::{AiMode, AiPedagogy};
use rune::{Key, KeyEvent, Mods};

use super::mentions::{ComposerPopup, ContextChip};
use super::proposals::ProposalStatus;
use super::tools::ToolProposal;

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

fn plain(rt: &mut Runtime<State>, key: Key) {
    press(rt, key, Mods::default());
}

fn shift(rt: &mut Runtime<State>, key: Key) {
    press(
        rt,
        key,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
}

fn primary() -> Mods {
    if cfg!(target_os = "macos") {
        Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        }
    } else {
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        }
    }
}

fn chord(rt: &mut Runtime<State>, character: char) {
    press(rt, Key::Command(character), primary());
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    for character in text.chars() {
        plain(rt, Key::Text(character.to_string()));
    }
}

fn focus_editor(rt: &mut Runtime<State>) {
    rt.update(|state, tx| tx.focus(crate::pane_key(state.active_pane, "editor"), false));
    rt.frame(0.0);
}

fn select_in_editor(rt: &mut Runtime<State>, needle: &str) {
    rt.update(|state, _| {
        let editor = &mut state.active_tab_mut().unwrap().editor;
        let start = editor
            .text
            .text
            .find(needle)
            .expect("the text is in the note");
        editor.text.set_selection(start, start + needle.len());
    });
    rt.frame(0.0);
}

/// Types into the composer the way a user does, so its popups and keys run.
fn focus_composer(rt: &mut Runtime<State>) {
    click(rt, "ai:prompt");
    assert_eq!(rt.presented_focus_key(), Some("ai:prompt"));
}

/// Sends `prompt` with the composer's Send button.
fn send(rt: &mut Runtime<State>, prompt: &str) {
    rt.update(|state, _| state.ai.prompt.replace_text(prompt));
    rt.frame(0.0);
    click(rt, "ai:send");
}

fn finish_turn(rt: &mut Runtime<State>, answer: &str) {
    inject(
        rt,
        vec![
            AiEvent::Delta(answer.into()),
            AiEvent::Completed {
                full_text: answer.into(),
            },
            AiEvent::Finished(Ok(())),
        ],
    );
}

fn suggested(question: &str, answer: &str) -> SuggestedFlashcard {
    SuggestedFlashcard {
        kind: SuggestedCardKind::SingleLine,
        question: question.into(),
        answer: answer.into(),
        markdown: String::new(),
    }
}

fn dispatched_agent_turns(rt: &Runtime<State>) -> usize {
    rt.state
        .ai
        .dispatched
        .iter()
        .filter(|effect| matches!(effect, AiEffect::AgentTurn { .. }))
        .count()
}

#[test]
fn the_header_switches_mode_cycles_study_styles_and_picks_a_model_in_place() {
    let vault = TestVault::new(&[("Note.md", "# Note\n\nBody.\n")]);
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    assert!(rt.find("ai:header").is_some());
    assert_eq!(rt.state.ai_mode(), AiMode::Agent, "Agent is the default");

    click(&mut rt, "ai:mode-toggle");
    assert_eq!(rt.state.ai_mode(), AiMode::Ask);
    click(&mut rt, "ai:mode-toggle");
    assert_eq!(rt.state.ai_mode(), AiMode::Agent);
    assert_eq!(
        rt.state.settings.config.ai.mode,
        AiMode::Agent,
        "the chat's choice leaves the vault setting alone"
    );

    let mut seen = Vec::new();
    for _ in 0..4 {
        click(&mut rt, "ai:pedagogy");
        seen.push(rt.state.ai_pedagogy());
    }
    assert_eq!(
        seen,
        [
            AiPedagogy::SocraticTutor,
            AiPedagogy::Feynman,
            AiPedagogy::ExamCoach,
            AiPedagogy::Standard
        ]
    );

    assert!(rt.find("ai:model:menu").is_none());
    click(&mut rt, "ai:model");
    assert!(rt.find("ai:model:menu").is_some());
    assert_eq!(rt.presented_focus_key(), Some("ai:model:option:0"));
    click(&mut rt, "ai:model:option:1");
    assert_eq!(rt.state.settings.config.ai.model, "gpt-b");
    assert!(
        rt.find("ai:model:menu").is_none(),
        "picking closes the menu"
    );
    assert!(has_text(&rt, "GPT B"));
}

#[test]
fn answers_render_markdown_with_code_actions_and_wikilinks_that_open_notes() {
    let vault = TestVault::new(&[
        ("Note.md", "# Note\n\nBody.\n"),
        ("Target.md", "# Target\n\nLinked.\n"),
    ]);
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    rt.update(|state, _| state.ai_set_mode(AiMode::Ask));
    send(&mut rt, "Show me");
    finish_turn(
        &mut rt,
        "# Overview\n\n```rust\nlet answer = 42;\n```\n\nSee [[Target]] for more.",
    );
    assert!(rt.find("ai:msg:0:0:h").is_some(), "the heading");
    assert!(rt.find("ai:msg:0:1:code").is_some(), "the code block");
    assert!(rt.find("ai:msg:0:1:code:copy").is_some());
    assert!(has_text(&rt, "let answer = 42;"));
    assert!(
        !texts(&rt).iter().any(|text| text.contains("```")),
        "fences are not shown as text"
    );

    rt.update(|state, _| {
        let editor = &mut state.active_tab_mut().unwrap().editor;
        let end = editor.text.text.len();
        editor.text.set_caret(end);
    });
    click(&mut rt, "ai:msg:0:1:code:insert");
    assert!(body(&rt).contains("let answer = 42;"));
    assert!(!body(&rt).contains("```"), "only the code is inserted");

    let link = "ai:msg:0\u{1f}wiki\u{1f}0\u{1f}Target";
    click(&mut rt, link);
    assert_eq!(rt.state.active_path(), Some("Target.md"));
}

fn agent_note() -> TestVault {
    TestVault::new(&[(
        "Note.md",
        "# Note\n\nTCP is fast.\n\nUDP is connectionless.\n",
    )])
}

/// An agent turn that read the note and proposed an edit and a new note.
fn agent_turn_with_proposals(rt: &mut Runtime<State>) {
    send(rt, "Fix the TCP line");
    let AiEffect::AgentTurn {
        input, snapshot, ..
    } = last_effect(rt)
    else {
        panic!("Agent mode sends an agent turn");
    };
    assert!(!input.request.tools.is_empty(), "tools go with the turn");
    assert!(snapshot.is_some(), "with a read-only vault snapshot");
    let source = body(rt);
    let edit = EditNoteProposal {
        path: "Note.md".into(),
        old_text: "TCP is fast.".into(),
        new_text: "TCP is reliable and ordered.".into(),
        rationale: "Accuracy".into(),
    };
    let diff = super::diff::compute_edit_diff("Note.md", &source, &edit.old_text, &edit.new_text)
        .expect("the edit applies");
    inject(
        rt,
        vec![
            AiEvent::StepStarted(1),
            AiEvent::ToolCallStarted {
                call_id: "c1".into(),
                name: "read_note".into(),
            },
            AiEvent::ToolCallFinished {
                call_id: "c1".into(),
                name: "read_note".into(),
                summary: "Read Note.md".into(),
                detail: Some("lines 1-5".into()),
                is_error: false,
            },
            AiEvent::Proposal(ToolProposal::EditNote(edit, diff)),
            AiEvent::Proposal(ToolProposal::CreateNote(CreateNoteProposal {
                path: "Transport.md".into(),
                content: "# Transport\n".into(),
                rationale: String::new(),
            })),
        ],
    );
    finish_turn(rt, "I propose a more precise line.");
}

#[test]
fn an_agent_turn_shows_its_trace_and_applies_a_diff_that_one_undo_reverts() {
    let vault = agent_note();
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    let original = body(&rt);
    agent_turn_with_proposals(&mut rt);

    assert!(rt.find("ai:turn:0:trace:toggle").is_some());
    assert!(rt.find("ai:turn:0:trace:steps").is_none(), "collapsed");
    click(&mut rt, "ai:turn:0:trace:toggle");
    assert!(rt.find("ai:turn:0:trace:steps").is_some());
    assert!(has_text(&rt, "Read Note.md"));
    click(&mut rt, "ai:turn:0:trace:toggle");
    assert!(rt.find("ai:turn:0:trace:steps").is_none());

    let edit = "ai:turn:0:proposal:1:edit";
    assert!(rt.find(&format!("{edit}:diff")).is_some());
    assert!(has_text(&rt, "TCP is fast."), "the removed line");
    assert!(
        has_text(&rt, "TCP is reliable and ordered."),
        "the added line"
    );
    assert!(has_text(&rt, "+1") && has_text(&rt, "−1"));
    assert_eq!(body(&rt), original, "nothing changes before approval");

    click(&mut rt, &format!("{edit}:accept"));
    assert!(body(&rt).contains("TCP is reliable and ordered."));
    assert!(!body(&rt).contains("TCP is fast."));
    assert_eq!(
        rt.state.ai.ui.proposal(1).unwrap().status,
        ProposalStatus::Applied
    );
    assert!(rt.find(&format!("{edit}:status")).is_some());
    assert!(rt.find(&format!("{edit}:accept")).is_none());

    focus_editor(&mut rt);
    chord(&mut rt, 'z');
    assert_eq!(body(&rt), original, "one undo reverts the whole edit");

    let create = "ai:turn:0:proposal:2:create";
    assert!(rt.find(&format!("{create}:preview")).is_some());
    click(&mut rt, &format!("{create}:dismiss"));
    assert_eq!(
        rt.state.ai.ui.proposal(2).unwrap().status,
        ProposalStatus::Dismissed
    );
    assert!(!vault.path().join("Transport.md").exists());
}

#[test]
fn quiz_hints_reveal_one_at_a_time_and_a_grade_turns_gaps_into_cards() {
    let vault = TestVault::new(&[
        ("Note.md", "# Note\n\nBody.\n"),
        ("Bio.md", "# Bio\n\nATP stores energy.\n"),
    ]);
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    rt.update(|state, _| state.ai_set_pedagogy(AiPedagogy::ExamCoach));
    send(&mut rt, "Quiz me");
    inject(
        &mut rt,
        vec![
            AiEvent::Proposal(ToolProposal::QuizQuestion(QuizQuestionProposal {
                question: "Why do cells need ATP?".into(),
                source_paths: vec!["Bio.md".into()],
                hints: vec!["Think about energy.".into(), "It is a currency.".into()],
                rubric_points: vec!["energy currency".into()],
            })),
            AiEvent::Proposal(ToolProposal::StudentGrade(StudentGradeProposal {
                score_level: GradeLevel::Partial,
                strengths: vec!["Named ATP".into()],
                gaps: vec!["Missed hydrolysis".into()],
                citations: vec!["[[Bio]]".into()],
                suggested_cards: vec![suggested("What releases ATP's energy?", "Hydrolysis")],
                skipped_cards: 0,
            })),
        ],
    );
    finish_turn(&mut rt, "Here is your question.");

    let quiz = "ai:turn:0:proposal:1:quiz";
    assert!(rt.find(&format!("{quiz}:question")).is_some());
    assert!(has_text(&rt, "Why do cells need ATP?"));
    assert!(rt.find(&format!("{quiz}:hint0")).is_none());
    click(&mut rt, &format!("{quiz}:hint"));
    assert!(rt.find(&format!("{quiz}:hint0")).is_some());
    assert!(rt.find(&format!("{quiz}:hint1")).is_none());
    click(&mut rt, &format!("{quiz}:hint"));
    assert!(rt.find(&format!("{quiz}:hint1")).is_some());
    assert!(
        rt.find(&format!("{quiz}:hint")).is_none(),
        "no more hints to show"
    );

    let grade = "ai:turn:0:proposal:2:grade";
    assert!(rt.find(&format!("{grade}:score")).is_some());
    assert!(rt.find(&format!("{grade}:strengths")).is_some());
    assert!(rt.find(&format!("{grade}:gaps")).is_some());
    assert!(has_text(&rt, "Missed hydrolysis"));

    assert!(rt.state.ai.ui.proposals.is_empty());
    click(&mut rt, &format!("{grade}:cards"));
    assert_eq!(rt.state.ai.ui.proposals.len(), 1);
    assert_eq!(rt.state.ai.ui.proposals[0].source.as_str(), "Bio.md");
    assert!(rt.find(&format!("{grade}:cards-status")).is_some());
    assert!(
        rt.find("ai:proposals").is_some(),
        "the tray shows the cards"
    );

    click(&mut rt, &format!("{grade}:source0"));
    assert_eq!(rt.state.active_path(), Some("Bio.md"), "the citation opens");
}

#[test]
fn the_composer_attaches_mentions_runs_slash_commands_recalls_and_breaks_lines() {
    let vault = TestVault::new(&[
        ("Note.md", "# Note\n\nBody.\n"),
        ("Bio/Cells.md", "# Cells\n\nMembranes.\n"),
    ]);
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    rt.state.ai.dispatched.clear();
    focus_composer(&mut rt);

    type_text(&mut rt, "@Cell");
    assert!(matches!(
        rt.state.ai.ui.composer_popup,
        ComposerPopup::Mention { .. }
    ));
    assert!(rt.find("ai:popup:0").is_some());
    plain(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.ai.ui.context_chips,
        [ContextChip::Note("Bio/Cells.md".into())]
    );
    assert!(rt.find("ai:chip:0").is_some());
    assert!(!rt.state.ai.prompt.text.contains("@Cell"));
    assert!(rt.state.ai.dispatched.is_empty(), "accepting does not send");

    type_text(&mut rt, "first");
    shift(&mut rt, Key::Enter);
    type_text(&mut rt, "second");
    assert_eq!(rt.state.ai.prompt.text, "first\nsecond");
    assert!(
        rt.state.ai.dispatched.is_empty(),
        "Shift+Enter breaks the line"
    );

    plain(&mut rt, Key::Enter);
    let AiEffect::AgentTurn { input, .. } = last_effect(&rt) else {
        panic!("Enter sends");
    };
    let sent = &input.request.messages.last().unwrap().content;
    assert!(sent.contains("Membranes."), "the chip's note goes along");
    assert!(sent.ends_with("first\nsecond"));
    assert!(rt.state.ai.prompt.text.is_empty());
    assert!(
        rt.state.ai.ui.context_chips.is_empty(),
        "chips are per message"
    );
    finish_turn(&mut rt, "Done.");

    focus_composer(&mut rt);
    plain(&mut rt, Key::Up);
    assert_eq!(rt.state.ai.prompt.text, "first\nsecond", "↑ recalls");
    assert_eq!(
        rt.presented_focus_key(),
        Some("ai:prompt"),
        "recalling keeps the keyboard in the composer"
    );

    rt.update(|state, _| state.ai.prompt.replace_text(""));
    rt.frame(0.0);
    type_text(&mut rt, "/tut");
    assert!(matches!(
        rt.state.ai.ui.composer_popup,
        ComposerPopup::Slash { .. }
    ));
    plain(&mut rt, Key::Enter);
    assert_eq!(rt.state.ai.prompt.text, "/tutor ");
    type_text(&mut rt, "photosynthesis");
    let before = dispatched_agent_turns(&rt);
    plain(&mut rt, Key::Enter);
    assert_eq!(rt.state.ai_pedagogy(), AiPedagogy::SocraticTutor);
    assert_eq!(dispatched_agent_turns(&rt), before + 1);
    assert_eq!(
        rt.state.ai.ui.turns.last().unwrap().shown_prompt(),
        "/tutor photosynthesis"
    );
}

#[test]
fn mod_k_rewrites_the_selection_with_a_diff_preview_and_one_undo() {
    let vault = agent_note();
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    let original = body(&rt);
    select_in_editor(&mut rt, "fast");
    focus_editor(&mut rt);
    chord(&mut rt, 'k');
    assert!(rt.state.ai.ui.inline.open);
    assert_eq!(rt.state.ai.ui.inline.selected_text, "fast");
    assert!(rt.find("ai:inline:bar").is_some());
    assert_eq!(rt.presented_focus_key(), Some("ai:inline:prompt"));

    type_text(&mut rt, "make it precise");
    plain(&mut rt, Key::Enter);
    let AiEffect::InlineEdit(input) = last_effect(&rt) else {
        panic!("Enter sends the instruction");
    };
    assert!(
        input
            .request
            .messages
            .last()
            .unwrap()
            .content
            .contains("make it precise")
    );
    assert!(input.context.as_ref().unwrap().used_selection);
    finish_inline(&mut rt, "reliable");
    assert!(rt.state.ai.ui.inline.diff.is_some());
    assert!(rt.find("ai:inline:diff").is_some());
    assert_eq!(body(&rt), original, "a preview changes nothing");

    plain(&mut rt, Key::Enter);
    assert!(body(&rt).contains("TCP is reliable."));
    assert!(!rt.state.ai.ui.inline.open, "applying closes the bar");
    focus_editor(&mut rt);
    chord(&mut rt, 'z');
    assert_eq!(body(&rt), original, "one undo reverts it");

    focus_editor(&mut rt);
    chord(&mut rt, 'k');
    assert!(rt.state.ai.ui.inline.open);
    plain(&mut rt, Key::Escape);
    assert!(!rt.state.ai.ui.inline.open, "Escape in the field dismisses");
    assert!(rt.find("ai:inline:bar").is_none());
    rt.frame(0.0);
    assert_eq!(
        rt.presented_focus_key(),
        Some(crate::pane_key(0, "editor").as_str()),
        "the keyboard returns to the note"
    );
}

fn finish_inline(rt: &mut Runtime<State>, text: &str) {
    inject(
        rt,
        vec![
            AiEvent::Delta(text.into()),
            AiEvent::Completed {
                full_text: text.into(),
            },
            AiEvent::Finished(Ok(())),
        ],
    );
}

#[test]
fn with_ai_off_mod_k_still_inserts_a_link() {
    let vault = agent_note();
    let mut rt = open(&vault, "Note.md");
    assert!(!rt.state.settings.config.ai.enabled);
    select_in_editor(&mut rt, "fast");
    focus_editor(&mut rt);
    chord(&mut rt, 'k');
    assert!(!rt.state.ai.ui.inline.open);
    assert!(
        body(&rt).contains("TCP is [[fast]]."),
        "the editor's own link command runs: {}",
        body(&rt)
    );
}

#[test]
fn a_spanish_quick_action_shows_spanish_in_the_user_bubble() {
    let vault = TestVault::new(&[("Nota.md", "# Nota\n\nLa célula es la unidad.\n")]);
    let mut rt = open(&vault, "Nota.md");
    connect(&mut rt);
    rt.update(|state, _| state.settings.config.general.language = core_config::Language::Es);
    crate::i18n::set(core_config::Language::Es);
    rt.frame(0.0);
    click(&mut rt, "ai:action:summarize");
    assert!(matches!(
        last_effect(&rt),
        AiEffect::RunQuickAction {
            action: core_ai::QuickAction::Summarize,
            ..
        }
    ));
    let shown = rt.state.ai.ui.turns[0].shown_prompt().to_owned();
    assert_eq!(shown, "Resumir");
    assert!(has_text(&rt, "Resumir"));
    assert!(
        !texts(&rt)
            .iter()
            .any(|text| text.contains("Summarize the note")),
        "the English instruction never reaches the bubble"
    );
    crate::i18n::set(core_config::Language::En);
}

#[test]
fn the_shell_shows_the_ribbon_button_busy_pill_and_explorer_actions() {
    let vault = TestVault::new(&[("Note.md", "# Note\n\nBody.\n"), ("Bio/Cells.md", "x")]);
    let mut rt = open(&vault, "Note.md");
    assert!(rt.find("ribbon:ai").is_none(), "hidden while AI is off");
    rt.update(|state, _| {
        state.notes.menu = Some(crate::notes_ops::Menu {
            path: "Note.md".into(),
            is_dir: false,
            x: 40.0,
            y: 100.0,
        });
    });
    rt.frame(0.0);
    assert!(rt.find("notes-menu:ai-ask").is_none());
    rt.update(|state, _| state.notes.menu = None);

    connect(&mut rt);
    assert!(rt.find("ribbon:ai").is_some());
    assert!(rt.find("statusbar:ai-busy").is_none());
    rt.update(|state, _| state.ai_set_mode(AiMode::Ask));
    send(&mut rt, "Hello");
    inject(&mut rt, vec![AiEvent::Delta("Hi".into())]);
    assert!(
        rt.find("statusbar:ai-busy").is_some(),
        "streaming shows a pill"
    );
    finish_turn(&mut rt, "Hi");
    assert!(rt.find("statusbar:ai-busy").is_none());

    rt.update(|state, _| {
        state.notes.menu = Some(crate::notes_ops::Menu {
            path: "Note.md".into(),
            is_dir: false,
            x: 40.0,
            y: 100.0,
        });
    });
    rt.frame(0.0);
    for key in [
        "notes-menu:ai-ask",
        "notes-menu:ai-flashcards",
        "notes-menu:ai-quiz",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    click(&mut rt, "notes-menu:ai-quiz");
    assert!(rt.state.notes.menu.is_none());
    assert!(matches!(last_effect(&rt), AiEffect::AgentTurn { .. }));

    rt.update(|state, _| state.settings.config.ai.enabled = false);
    rt.frame(0.0);
    assert!(rt.find("ribbon:ai").is_none());
}

// ---------------------------------------------------------------------------------------------
// Study Mode entry points
// ---------------------------------------------------------------------------------------------

fn open_study(vault: &TestVault, note: &str) -> Runtime<State> {
    crate::i18n::set(core_config::Language::En);
    let mut state = State::open_with(vec![vault.path().to_path_buf()], true, false);
    state.study = crate::study::Study::new(true);
    state.open_sync(note).unwrap();
    let mut rt = Runtime::new(state, view, (1500.0, 900.0), Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

fn study_key(rt: &mut Runtime<State>, text: &str) {
    plain(rt, Key::Text(text.to_owned()));
}

#[test]
fn a_revealed_card_explains_itself_with_ai_but_a_mock_exam_does_not() {
    let vault = TestVault::new(&[
        ("Note.md", "# Note\n"),
        (
            "Locks.md",
            "#flashcards\n\nMutex :: A lock\nSemaphore :: A counter\n",
        ),
    ]);
    let mut rt = open_study(&vault, "Note.md");
    connect(&mut rt);
    rt.update(|state, _| state.start_study(crate::study::Scope::Vault));
    rt.frame(0.0);
    assert!(rt.state.study.is_open());
    assert!(
        rt.find("study:ai-explain").is_none(),
        "the answer is still hidden"
    );
    study_key(&mut rt, " ");
    assert!(rt.find("study:ai-explain").is_some());
    let agent_turns = dispatched_agent_turns(&rt);
    study_key(&mut rt, "e");
    assert!(!rt.state.study.is_open(), "the session steps aside");
    assert_eq!(rt.state.right.view, crate::rightpanel::View::Ai);
    assert_eq!(dispatched_agent_turns(&rt), agent_turns + 1);
    let AiEffect::AgentTurn { input, .. } = last_effect(&rt) else {
        panic!("an explanation was asked for");
    };
    let sent = &input.request.messages.last().unwrap().content;
    assert!(
        sent.contains("[[Locks.md]]"),
        "the card's source note is named"
    );
    assert!(sent.contains("Question: ") && sent.contains("Answer: "));
    assert!(
        rt.state.ai.ui.turns[0]
            .shown_prompt()
            .starts_with("Explain with AI: ")
    );
    finish_turn(&mut rt, "A mutex lets one thread in at a time.");

    rt.update(|state, _| state.start_session(crate::study::Scope::Vault, crate::study::Mode::Mock));
    rt.state.drain_study(1.0);
    rt.frame(0.0);
    study_key(&mut rt, " ");
    assert!(
        rt.find("study:ai-explain").is_none(),
        "a mock exam never offers help"
    );
    let before = rt.state.ai.dispatched.len();
    study_key(&mut rt, "e");
    assert!(rt.state.study.is_open(), "e does nothing in a mock exam");
    assert_eq!(rt.state.ai.dispatched.len(), before);
}

#[test]
fn the_study_hub_offers_weak_topics_mock_orals_and_triage_when_behind() {
    let today = time::OffsetDateTime::now_utc().date();
    let many: String = (0..60)
        .map(|n| format!("Term {n} :: Meaning {n}\n"))
        .collect();
    let vault = TestVault::new(&[
        ("Note.md", "# Note\n"),
        ("Calm.md", "#flashcards\n\nCell :: Unit\n"),
        ("Cram.md", &format!("#flashcards\n\n{many}")),
    ]);
    let exam = |id: &str, subject: &str, days: i64| core_review::Exam {
        id: id.to_owned(),
        name: format!("Exam {id}"),
        date: today + time::Duration::days(days),
        subject: core_review::Subject::parse(subject),
        priority_notes: Vec::new(),
    };
    let exams = [exam("calm", "Calm.md", 30), exam("cram", "Cram.md", 1)]
        .iter()
        .map(|exam| exam.to_jsonl() + "\n")
        .collect::<String>();
    let exams_path = vault.path().join(core_review::EXAMS_PATH);
    std::fs::create_dir_all(exams_path.parent().unwrap()).unwrap();
    std::fs::write(&exams_path, exams).unwrap();

    let mut rt = open_study(&vault, "Note.md");
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    assert!(
        rt.find("study:ai-weak-topics").is_none(),
        "no AI actions while it is off"
    );
    assert!(rt.find("study:exam:mock-oral:calm").is_none());
    rt.update(|state, _| state.close_study());

    connect(&mut rt);
    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    assert!(rt.find("study:ai-weak-topics").is_some());
    assert!(rt.find("study:exam:mock-oral:calm").is_some());
    assert!(rt.find("study:exam:mock-oral:cram").is_some());
    assert!(
        rt.find("study:exam:triage:calm").is_none(),
        "an exam on pace needs no triage"
    );
    assert!(rt.find("study:exam:triage:cram").is_some());

    click(&mut rt, "study:exam:mock-oral:calm");
    assert!(!rt.state.study.is_open());
    assert_eq!(rt.state.right.view, crate::rightpanel::View::Ai);
    assert_eq!(rt.state.ai_pedagogy(), AiPedagogy::ExamCoach);
    assert!(matches!(last_effect(&rt), AiEffect::AgentTurn { .. }));
    finish_turn(&mut rt, "First question: what is a cell?");

    rt.update(|state, _| state.open_planner());
    rt.frame(0.0);
    click(&mut rt, "study:ai-weak-topics");
    assert!(!rt.state.study.is_open());
    assert_eq!(rt.state.ai_pedagogy(), AiPedagogy::SocraticTutor);
    assert!(matches!(last_effect(&rt), AiEffect::AgentTurn { .. }));
}

// ---------------------------------------------------------------------------------------------
// Sign-out, backlinks and the exact disclosure
// ---------------------------------------------------------------------------------------------

#[test]
fn signing_out_during_an_answer_stops_it_and_then_signs_out() {
    let vault = TestVault::new(&[("Note.md", "# Note\n\nBody.\n")]);
    let mut rt = open(&vault, "Note.md");
    connect(&mut rt);
    rt.update(|state, _| state.ai_set_mode(AiMode::Ask));
    send(&mut rt, "Long answer please");
    inject(&mut rt, vec![AiEvent::Delta("Partial".into())]);
    assert!(rt.state.ai.ui.chat_busy());
    rt.update(|state, _| state.ai_sign_out());
    rt.frame(0.0);
    assert!(
        matches!(last_effect(&rt), AiEffect::SignOut),
        "the sign-out runs as soon as the answer stops"
    );
    assert!(!rt.state.ai.ui.pending_sign_out);
    assert_eq!(rt.state.ai.ui.auth_phase, AuthPhase::SigningOut);
    assert!(
        rt.state.ai.ui.turns[0].failed.is_none(),
        "a stop is not an error"
    );
    inject(&mut rt, vec![AiEvent::SignedOut, AiEvent::Finished(Ok(()))]);
    assert_eq!(rt.state.ai.ui.auth_phase, AuthPhase::SignedOut);
    assert!(rt.state.ai.ui.turns.is_empty());
    assert!(rt.find("ai:sign-in").is_some());
}

#[test]
fn backlinks_join_the_context_only_while_included_and_the_disclosure_is_exact() {
    let vault = TestVault::new(&[
        ("Target.md", "# Target\n\nTCP keeps order.\n"),
        ("Uses.md", "# Uses\n\nSee [[Target]] for ordering.\n"),
        ("Other.md", "# Other\n\nAlso [[Target]].\n"),
    ]);
    let mut rt = open(&vault, "Target.md");
    connect(&mut rt);
    let snippets = rt.state.ai_backlink_snippets("Target.md");
    let mut sources: Vec<&str> = snippets.iter().map(|(path, _)| path.as_str()).collect();
    sources.sort();
    assert_eq!(sources, ["Other.md", "Uses.md"]);
    assert!(
        snippets
            .iter()
            .any(|(_, line)| line.contains("See [[Target]] for ordering."))
    );

    let expected = |rt: &Runtime<State>, with_backlinks: bool| {
        let editor = rt.state.active_editor().unwrap();
        core_ai::build_note_context(
            core_ai::NoteContextInput {
                path: "Target.md".into(),
                title: "Target".into(),
                content: editor.source(),
                selection: None,
                backlink_snippets: if with_backlinks {
                    rt.state.ai_backlink_snippets("Target.md")
                } else {
                    Vec::new()
                },
            },
            core_ai::DEFAULT_CONTEXT_BUDGET,
        )
    };

    let disclosure = rt.state.ai_disclosure().unwrap();
    let (summary, context) = expected(&rt, true);
    assert_eq!(disclosure.total_chars, summary.char_count);
    assert_eq!(disclosure.total_chars, context.chars().count());
    assert_eq!(disclosure.backlinks, 2);
    assert!(rt.find("ai:backlinks").is_some());

    rt.update(|state, _| state.ai_quick_action(core_ai::QuickAction::Summarize));
    let AiEffect::RunQuickAction { input, .. } = last_effect(&rt) else {
        panic!("a quick action");
    };
    assert_eq!(
        input.context.as_ref().unwrap().char_count,
        disclosure.total_chars,
        "the badge counts exactly what is sent"
    );
    assert!(
        input
            .request
            .messages
            .last()
            .unwrap()
            .content
            .contains("for ordering"),
        "a backlink line travels with the note"
    );
    finish_turn(&mut rt, "Summary.");

    click(&mut rt, "ai:backlinks");
    assert!(!rt.state.ai.ui.include_backlinks);
    let disclosure = rt.state.ai_disclosure().unwrap();
    let (summary, _) = expected(&rt, false);
    assert_eq!(disclosure.total_chars, summary.char_count);
    assert_eq!(disclosure.backlinks, 0);
    rt.update(|state, _| state.ai_quick_action(core_ai::QuickAction::Summarize));
    let AiEffect::RunQuickAction { input, .. } = last_effect(&rt) else {
        panic!("a quick action");
    };
    assert!(
        !input
            .request
            .messages
            .last()
            .unwrap()
            .content
            .contains("for ordering")
    );
    assert_eq!(input.context.as_ref().unwrap().extra_notes, 0);
}
