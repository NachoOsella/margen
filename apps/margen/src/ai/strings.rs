//! English and Spanish text for the AI panel and the AI settings page.
//!
//! Every helper reads the active language at call time. Worker errors are localized here, on the
//! UI thread, and never include provider detail strings, which may echo request content.

#![cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the catalog lands before the panel views that show every label"
    )
)]

use core_ai::{AgentToolName, AiError, GradeLevel, SuggestedCardKind};
use core_config::{AiMode, AiPedagogy};

use crate::i18n::{Lang, active, group_separator};

macro_rules! labels {
    ($($variant:ident => $en:literal, $es:literal;)*) => {
        /// One label of the AI panel.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[allow(clippy::enum_variant_names)]
        pub enum Label {
            $($variant),*
        }

        impl Label {
            /// The text in the active language.
            pub fn text(self) -> &'static str {
                match active() {
                    Lang::En => self.en(),
                    Lang::Es => self.es(),
                }
            }

            fn en(self) -> &'static str {
                match self {
                    $(Self::$variant => $en),*
                }
            }

            fn es(self) -> &'static str {
                match self {
                    $(Self::$variant => $es),*
                }
            }

            #[cfg(test)]
            pub const ALL: &'static [Label] = &[$(Self::$variant),*];
        }
    };
}

labels! {
    Tab => "AI", "IA";
    Title => "AI assistant", "Asistente de IA";
    SignIn => "Sign in with ChatGPT", "Iniciar sesión con ChatGPT";
    SignOut => "Sign out", "Cerrar sesión";
    Intro => "Ask about the open note, summarize it, practice for an exam or turn it into flashcards.",
        "Preguntá sobre la nota abierta, resumila, practicá para un examen o convertila en tarjetas.";
    OpenSettings => "AI settings", "Ajustes de IA";
    Loading => "Checking your ChatGPT account…", "Revisando tu cuenta de ChatGPT…";
    Starting => "Opening your browser…", "Abriendo tu navegador…";
    Waiting => "Finish signing in in your browser…", "Terminá de iniciar sesión en tu navegador…";
    WaitingHelp => "Margen connects as soon as you approve access. You can close the browser tab afterwards.",
        "Margen se conecta en cuanto aprobás el acceso. Después podés cerrar la pestaña del navegador.";
    Connecting => "Connecting to ChatGPT…", "Conectando con ChatGPT…";
    SigningOut => "Signing out…", "Cerrando sesión…";
    Refreshing => "Refreshing models…", "Actualizando modelos…";
    ReopenBrowser => "Reopen browser", "Volver a abrir el navegador";
    Cancel => "Cancel", "Cancelar";
    Connected => "Connected", "Conectado";
    Account => "ChatGPT account", "Cuenta de ChatGPT";
    AccountHelp => "Use your ChatGPT plan. Margen opens your browser to sign in; no API key needed.",
        "Usá tu plan de ChatGPT. Margen abre tu navegador para iniciar sesión; no necesitás una clave de API.";
    ChatGpt => "ChatGPT", "ChatGPT";
    Model => "Model", "Modelo";
    ModelHelp => "The model every chat and quick action uses.", "El modelo que usan el chat y las acciones rápidas.";
    NoModels => "No models loaded", "No hay modelos cargados";
    RefreshModels => "Refresh models", "Actualizar modelos";
    ClearChat => "Clear chat", "Borrar chat";
    IncludeNote => "Include note context", "Incluir el contexto de la nota";
    NoContext => "No note context will be sent", "No se enviará contexto de la nota";
    NoNote => "No note open", "No hay una nota abierta";
    Truncated => "Truncated", "Recortado";
    Summarize => "Summarize", "Resumir";
    Explain => "Explain", "Explicar";
    Improve => "Improve", "Mejorar";
    SuggestCards => "Suggest flashcards", "Sugerir tarjetas";
    CardsShort => "Flashcards", "Tarjetas";
    FolderCards => "Flashcards from a folder", "Tarjetas de una carpeta";
    FolderPath => "Folder in this vault", "Carpeta de esta bóveda";
    FolderInstructions => "Study instructions (optional)", "Instrucciones de estudio (opcional)";
    FolderInstructionsExample => "E.g. Focus on definitions.", "Ej.: Priorizá las definiciones.";
    FolderDisclosure => "Margen sends Markdown notes in this folder and its subfolders to the AI provider, one note at a time.",
        "Margen envía al proveedor de IA las notas Markdown de la carpeta y sus subcarpetas, de a una por vez.";
    FolderNotFound => "Choose an existing folder in this vault.", "Elegí una carpeta de esta bóveda.";
    FolderNoCards => "No flashcards were suggested for this folder.", "No se sugirieron tarjetas para esta carpeta.";
    GenerateCards => "Generate flashcards", "Generar tarjetas";
    SaveCards => "Save to AI Flashcards", "Guardar en AI Flashcards";
    SavingCards => "Saving flashcards…", "Guardando tarjetas…";
    CardsNoteSaved => "Saved to AI Flashcards.md.", "Tarjetas guardadas en AI Flashcards.md.";
    CardsFileTaken => "AI Flashcards.md already exists and is not the AI flashcards file. Rename it before saving.",
        "Ya existe un archivo AI Flashcards.md que no es el de tarjetas con IA. Renombralo antes de guardar.";
    CardsUnsaved => "Save or resolve your edits to AI Flashcards.md first.", "Primero guardá o resolvé los cambios en AI Flashcards.md.";
    QuickActions => "Quick actions", "Acciones rápidas";
    NoteRequired => "Open a note and include its context to use quick actions.",
        "Abrí una nota e incluí su contexto para usar las acciones rápidas.";
    Proposals => "Suggested flashcards", "Tarjetas sugeridas";
    Dismiss => "Dismiss", "Descartar";
    InsertIntoNote => "Insert into note", "Insertar en la nota";
    Placeholder => "Ask about this note…", "Preguntá sobre esta nota…";
    PlaceholderNoNote => "Ask anything…", "Preguntá lo que quieras…";
    Prompt => "Message", "Mensaje";
    Send => "Send", "Enviar";
    Stop => "Stop", "Detener";
    Thinking => "Thinking…", "Pensando…";
    Generating => "Generating flashcards…", "Generando tarjetas…";
    EmptyChat => "Ask a question or pick a quick action. Only what the context bar shows is sent.",
        "Hacé una pregunta o elegí una acción rápida. Solo se envía lo que muestra la barra de contexto.";
    Enable => "Enable AI", "Activar IA";
    EnableHelp => "Show the assistant and allow requests to the AI provider from this vault.",
        "Muestra el asistente y permite pedidos al proveedor de IA desde esta bóveda.";
    Disabled => "AI is turned off for this vault.", "La IA está desactivada en esta bóveda.";
    TurnOn => "Turn on AI", "Activar IA";
    Assistant => "Assistant", "Asistente";
    Privacy => "Privacy", "Privacidad";
    PrivacyNote => "AI is opt-in. Margen sends note text only when you submit a request, shows which note, selection or folder it will use, and never writes to your notes without your approval. In Agent mode the assistant may read other notes when vault reads are allowed. Requests go out with store: false. Margen logs metadata (model, action, tool names, note paths and character counts, never the text) to .app/local/ai-log.jsonl and keeps your chats in .app/local/ai-sessions. Neither is ever synced.",
        "La IA es opcional. Margen solo envía texto de notas cuando hacés un pedido, muestra qué nota, selección o carpeta va a usar y nunca escribe en tus notas sin tu aprobación. En modo Agente, el asistente puede leer otras notas si permitís la lectura de la bóveda. Los pedidos se envían con store: false. Margen registra metadatos (modelo, acción, nombres de herramientas, rutas de notas y cantidad de caracteres, nunca el texto) en .app/local/ai-log.jsonl y guarda tus chats en .app/local/ai-sessions. Nada de eso se sincroniza.";
    Reconnect => "Reconnect", "Reconectar";
    ChooseModel => "Choose a model in AI settings to start.", "Elegí un modelo en Ajustes de IA para empezar.";
    InsertedText => "Inserted into the note.", "Insertado en la nota.";
    NoEditor => "Open the note in the editor to insert text.", "Abrí la nota en el editor para insertar texto.";
    KindLine => "Q&A", "P&R";
    KindMultiline => "Multiline", "Multilínea";
    KindCloze => "Cloze", "Huecos";
    ErrUnauthorized => "The AI provider did not accept your credentials. Sign in again or check your API key.",
        "El proveedor de IA no aceptó tus credenciales. Volvé a iniciar sesión o revisá tu clave de API.";
    ErrQuota => "You reached your AI usage limit. Try again later or check your plan or billing.",
        "Alcanzaste tu límite de uso de IA. Probá más tarde o revisá tu plan o facturación.";
    ErrRate => "Too many requests. Wait a moment and try again.",
        "Demasiados pedidos. Esperá un momento y volvé a intentar.";
    ErrNetwork => "Could not reach the AI provider. Check your connection.",
        "No se pudo conectar con el proveedor de IA. Revisá tu conexión.";
    ErrBadRequest => "The AI provider rejected the request.", "El proveedor de IA rechazó el pedido.";
    ErrParse => "The AI provider returned a response Margen could not read.",
        "El proveedor de IA devolvió una respuesta que Margen no pudo leer.";
    ErrContextTooLong => "The conversation and note context are too long for this model. Start a new chat or send a shorter selection.",
        "La conversación y el contexto de la nota son demasiado largos para este modelo. Empezá un chat nuevo o enviá una selección más corta.";
    ErrModelNotFound => "The selected model is not available. Refresh the models and pick another one.",
        "El modelo elegido no está disponible. Actualizá los modelos y elegí otro.";
    ErrServerUnavailable => "The AI provider is temporarily unavailable. Try again in a few minutes.",
        "El proveedor de IA no está disponible por el momento. Probá de nuevo en unos minutos.";
    ErrToolLoopLimit => "The agent reached its step limit before finishing. Ask a narrower question or raise the step limit in AI settings.",
        "El agente llegó a su límite de pasos sin terminar. Hacé una pregunta más acotada o subí el límite en Ajustes de IA.";
    ErrGeneric => "The AI operation could not be completed.", "No se pudo completar la operación de IA.";

    // Modes and study styles
    ModeAsk => "Ask", "Preguntar";
    ModeAgent => "Agent", "Agente";
    ModeHelp => "Ask answers from the context you see. Agent can search and read your vault and propose changes for you to approve.",
        "Preguntar responde con el contexto que ves. Agente puede buscar y leer en tu bóveda y proponer cambios que vos aprobás.";
    PedagogyLabel => "Study style", "Estilo de estudio";
    PedagogyHelp => "How the assistant teaches: plain answers, guiding questions, checking your explanation, or exam practice.",
        "Cómo enseña el asistente: respuestas directas, preguntas guía, revisión de tu explicación o práctica de examen.";
    PedagogyStandard => "Assistant", "Asistente";
    PedagogySocratic => "Socratic tutor", "Tutor socrático";
    PedagogyFeynman => "Feynman", "Feynman";
    PedagogyExamCoach => "Exam coach", "Entrenador de examen";

    // Providers and settings
    Provider => "Provider", "Proveedor";
    ProviderHelp => "Where requests go: your ChatGPT plan, an OpenAI API key, or a local Ollama server.",
        "Adónde van los pedidos: tu plan de ChatGPT, una clave de API de OpenAI o un servidor local de Ollama.";
    ProviderChatGpt => "ChatGPT", "ChatGPT";
    ProviderOpenAi => "OpenAI API key", "Clave de API de OpenAI";
    ProviderOllama => "Ollama (local)", "Ollama (local)";
    Connection => "Connection", "Conexión";
    ApiKey => "API key", "Clave de API";
    ApiKeyHelp => "Stored on this device only, never in the vault or in sync.",
        "Se guarda solo en este dispositivo, nunca en la bóveda ni en la sincronización.";
    ApiKeyPlaceholder => "sk-…", "sk-…";
    SaveApiKey => "Save key", "Guardar clave";
    ClearApiKey => "Remove key", "Quitar clave";
    ApiKeySaved => "Key saved", "Clave guardada";
    ApiKeyMissing => "No key saved", "No hay clave guardada";
    ApiKeyError => "Could not save the API key on this device.", "No se pudo guardar la clave de API en este dispositivo.";
    BaseUrl => "Server URL", "URL del servidor";
    BaseUrlHelp => "Leave empty to use the default endpoint.", "Dejalo vacío para usar el servidor predeterminado.";
    BaseUrlPlaceholderOpenAi => "https://api.openai.com/v1", "https://api.openai.com/v1";
    BaseUrlPlaceholderOllama => "http://localhost:11434", "http://localhost:11434";
    AgentPreferences => "Agent and study", "Agente y estudio";
    DefaultMode => "Default mode", "Modo predeterminado";
    AllowVaultReads => "Allow vault reads", "Permitir lectura de la bóveda";
    AllowVaultReadsHelp => "Let the agent search and read notes beyond the open one. Every tool call is shown and logged without its text.",
        "Permite que el agente busque y lea notas además de la abierta. Cada herramienta usada se muestra y se registra sin su texto.";
    MaxAgentSteps => "Agent step limit", "Límite de pasos del agente";
    MaxAgentStepsHelp => "The most model requests one agent answer may use.",
        "La cantidad máxima de pedidos al modelo que puede usar una respuesta del agente.";
    FlashcardTarget => "Save flashcards to", "Guardar tarjetas en";
    FlashcardTargetHelp => "Where accepted AI flashcards are written.", "Dónde se escriben las tarjetas de IA que aceptás.";
    TargetCentralFile => "AI Flashcards.md", "AI Flashcards.md";
    TargetCurrentNote => "Source note", "Nota de origen";
    ClearSessions => "Clear local AI chats", "Borrar chats de IA locales";
    ClearSessionsHelp => "Delete the chats saved on this device for this vault. Your notes are not affected.",
        "Borra los chats guardados en este dispositivo para esta bóveda. Tus notas no se tocan.";
    SessionsCleared => "Local AI chats cleared.", "Se borraron los chats de IA locales.";
    SessionsClearFailed => "Could not clear the local AI chats.", "No se pudieron borrar los chats de IA locales.";

    // Sessions and chat
    NewChat => "New chat", "Nuevo chat";
    ChatHistory => "Chat history", "Historial de chats";
    NoSavedSessions => "No saved chats yet.", "Todavía no hay chats guardados.";
    UntitledChat => "Untitled chat", "Chat sin título";
    DeleteSession => "Delete chat", "Borrar chat";
    Copy => "Copy", "Copiar";
    Copied => "Copied", "Copiado";
    Regenerate => "Regenerate", "Regenerar";
    Retry => "Retry", "Reintentar";
    InsertAtCursor => "Insert at cursor", "Insertar en el cursor";
    ReplaceSelection => "Replace selection", "Reemplazar selección";
    AppendToNote => "Append to note", "Agregar al final de la nota";
    JumpToBottom => "Jump to latest", "Ir al final";
    IncludeBacklinks => "Include backlinks", "Incluir backlinks";
    AddContextHint => "Type @ to add a note, folder or #tag", "Escribí @ para sumar una nota, carpeta o #etiqueta";
    ContextChipRemove => "Remove from context", "Quitar del contexto";
    ToolStepsSummary => "Steps", "Pasos";
    ToolSearching => "Searching the vault", "Buscando en la bóveda";
    ToolReading => "Reading note", "Leyendo nota";
    ToolListing => "Listing folder", "Listando carpeta";
    ToolLinks => "Checking links", "Revisando enlaces";
    ToolTags => "Listing tags", "Listando etiquetas";
    ToolStudy => "Checking study progress", "Revisando el progreso de estudio";
    ToolCards => "Checking existing flashcards", "Revisando las tarjetas existentes";
    ToolProposing => "Preparing a proposal", "Preparando una propuesta";
    ToolUnknown => "Using a tool", "Usando una herramienta";

    // Proposals and study cards
    ApplyEdit => "Apply edit", "Aplicar cambio";
    EditApplied => "Edit applied. Undo with Ctrl+Z.", "Cambio aplicado. Deshacelo con Ctrl+Z.";
    CreateNote => "Create note", "Crear nota";
    NoteCreated => "Note created.", "Nota creada.";
    OpenNote => "Open note", "Abrir nota";
    DiffSummary => "Proposed changes", "Cambios propuestos";
    ShowHint => "Show hint", "Mostrar pista";
    QuizQuestionTitle => "Practice question", "Pregunta de práctica";
    RubricTitle => "Feedback", "Devolución";
    Strengths => "What you got right", "Lo que está bien";
    Gaps => "What is missing", "Lo que falta";
    Sources => "Sources", "Fuentes";
    CreateGapFlashcards => "Create flashcards from my gaps", "Crear tarjetas de mis lagunas";
    GapFlashcardsAdded => "Flashcards for your gaps were added.", "Se agregaron tarjetas para tus lagunas.";
    GradeExcellent => "Excellent", "Excelente";
    GradeGood => "Good", "Bien";
    GradePartial => "Partial", "Parcial";
    GradeInsufficient => "Insufficient", "Insuficiente";

    // Study workflows
    ExplainWithAi => "Explain with AI", "Explicar con IA";
    PracticeWeakTopics => "Practice weak topics with AI", "Practicar puntos débiles con IA";
    MockOralExam => "Mock oral exam with AI", "Simulacro oral con IA";
    TriageExam => "Prioritize for this exam", "Priorizar para este examen";
    CheckCoverage => "Check flashcard coverage", "Revisar cobertura de tarjetas";
    OrganizeNote => "Organize this note", "Ordenar esta nota";
    SelfTestCallout => "Add a self-test", "Agregar autoevaluación";
    VisualDiagram => "Draw a diagram", "Armar un esquema";

    // Inline bar and context menus
    InlinePlaceholder => "Tell the AI what to change…", "Decile a la IA qué cambiar…";
    InlineApply => "Apply", "Aplicar";
    InlineContinueInPanel => "Continue in panel", "Seguir en el panel";
    ContextMenuAskAi => "Ask AI", "Preguntarle a la IA";
    ContextMenuFlashcards => "AI flashcards from this note", "Tarjetas con IA de esta nota";
    ContextMenuFolderFlashcards => "AI flashcards from this folder", "Tarjetas con IA de esta carpeta";
    ContextMenuExplain => "Explain with AI", "Explicar con IA";
    ContextMenuImprove => "Improve with AI", "Mejorar con IA";
    ContextMenuQuiz => "Quiz me on this", "Tomame examen de esto";
}

/// A localized, detail-free message for a worker error.
pub fn error(error: &AiError) -> String {
    match error {
        AiError::Unauthorized | AiError::InvalidGrant => Label::ErrUnauthorized.text().to_owned(),
        AiError::QuotaExceeded => Label::ErrQuota.text().to_owned(),
        AiError::RateLimited {
            retry_after_secs: Some(seconds),
        } => match active() {
            Lang::En => format!("Too many requests. Try again in {seconds} s."),
            Lang::Es => format!("Demasiados pedidos. Volvé a intentar en {seconds} s."),
        },
        AiError::RateLimited { .. } => Label::ErrRate.text().to_owned(),
        AiError::Network(_) => Label::ErrNetwork.text().to_owned(),
        AiError::BadRequest(_) => Label::ErrBadRequest.text().to_owned(),
        AiError::Parse(_) => Label::ErrParse.text().to_owned(),
        AiError::ServerUnavailable => Label::ErrServerUnavailable.text().to_owned(),
        AiError::ContextTooLong => Label::ErrContextTooLong.text().to_owned(),
        AiError::ModelNotFound => Label::ErrModelNotFound.text().to_owned(),
        AiError::ToolLoopLimit => Label::ErrToolLoopLimit.text().to_owned(),
        AiError::Cancelled | AiError::InvalidState(_) => Label::ErrGeneric.text().to_owned(),
    }
}

pub fn mode_label(mode: AiMode) -> &'static str {
    match mode {
        AiMode::Ask => Label::ModeAsk.text(),
        AiMode::Agent => Label::ModeAgent.text(),
    }
}

pub fn pedagogy_label(mode: AiPedagogy) -> &'static str {
    match mode {
        AiPedagogy::Standard => Label::PedagogyStandard.text(),
        AiPedagogy::SocraticTutor => Label::PedagogySocratic.text(),
        AiPedagogy::Feynman => Label::PedagogyFeynman.text(),
        AiPedagogy::ExamCoach => Label::PedagogyExamCoach.text(),
    }
}

/// The trace line for a tool the agent called, by its wire name.
pub fn tool_label(name: &str) -> &'static str {
    let label = match AgentToolName::parse(name) {
        Some(AgentToolName::SearchVault) => Label::ToolSearching,
        Some(AgentToolName::ReadNote) => Label::ToolReading,
        Some(AgentToolName::ListFolder) => Label::ToolListing,
        Some(AgentToolName::GetLinks) => Label::ToolLinks,
        Some(AgentToolName::ListTags) => Label::ToolTags,
        Some(AgentToolName::GetStudyOverview) => Label::ToolStudy,
        Some(AgentToolName::GetExistingCards) => Label::ToolCards,
        Some(
            AgentToolName::ProposeEditNote
            | AgentToolName::ProposeCreateNote
            | AgentToolName::ProposeFlashcards
            | AgentToolName::ProposeQuizQuestion
            | AgentToolName::GradeStudentAnswer,
        ) => Label::ToolProposing,
        None => Label::ToolUnknown,
    };
    label.text()
}

pub fn grade_label(level: GradeLevel) -> &'static str {
    match level {
        GradeLevel::Excellent => Label::GradeExcellent.text(),
        GradeLevel::Good => Label::GradeGood.text(),
        GradeLevel::Partial => Label::GradePartial.text(),
        GradeLevel::Insufficient => Label::GradeInsufficient.text(),
    }
}

/// "Step 2 of 8".
pub fn step_progress(step: u8, max_steps: u8) -> String {
    match active() {
        Lang::En => format!("Step {step} of {max_steps}"),
        Lang::Es => format!("Paso {step} de {max_steps}"),
    }
}

/// "Note 3 of 12 · Biology/Cells.md".
pub fn folder_progress(current: usize, total: usize, note_path: &str) -> String {
    let (current, total) = (number(current), number(total));
    match active() {
        Lang::En => format!("Note {current} of {total} · {note_path}"),
        Lang::Es => format!("Nota {current} de {total} · {note_path}"),
    }
}

/// Why fewer cards arrived than the model wrote.
pub fn skipped_cards_note(skipped: usize) -> String {
    let count = number(skipped);
    match (active(), skipped == 1) {
        (Lang::En, true) => "1 card was skipped because it was not a valid flashcard.".to_owned(),
        (Lang::En, false) => {
            format!("{count} cards were skipped because they were not valid flashcards.")
        }
        (Lang::Es, true) => "Se omitió 1 tarjeta porque no era válida.".to_owned(),
        (Lang::Es, false) => format!("Se omitieron {count} tarjetas porque no eran válidas."),
    }
}

/// The confirmation after clearing local chats.
pub fn sessions_cleared(count: usize) -> String {
    let number = number(count);
    match (active(), count) {
        (Lang::En, 0) => "There were no local AI chats to clear.".to_owned(),
        (Lang::En, 1) => "Cleared 1 local AI chat.".to_owned(),
        (Lang::En, _) => format!("Cleared {number} local AI chats."),
        (Lang::Es, 0) => "No había chats de IA locales para borrar.".to_owned(),
        (Lang::Es, 1) => "Se borró 1 chat de IA local.".to_owned(),
        (Lang::Es, _) => format!("Se borraron {number} chats de IA locales."),
    }
}

/// "Show hint (1/3)", or "Show hint" when the question has no hints left to count.
pub fn hint_button(revealed: usize, total: usize) -> String {
    if total == 0 {
        return Label::ShowHint.text().to_owned();
    }
    format!(
        "{} ({}/{total})",
        Label::ShowHint.text(),
        revealed.min(total)
    )
}

/// "Create 3 flashcards from my gaps".
pub fn create_gap_cards_label(count: usize) -> String {
    match (active(), count) {
        (_, 0) => Label::CreateGapFlashcards.text().to_owned(),
        (Lang::En, 1) => "Create 1 flashcard from my gaps".to_owned(),
        (Lang::En, _) => format!("Create {} flashcards from my gaps", number(count)),
        (Lang::Es, 1) => "Crear 1 tarjeta de mis lagunas".to_owned(),
        (Lang::Es, _) => format!("Crear {} tarjetas de mis lagunas", number(count)),
    }
}

/// Whether the cure for `error` is signing in again.
pub fn needs_reconnect(error: &AiError) -> bool {
    matches!(error, AiError::Unauthorized | AiError::InvalidGrant)
}

pub fn kind(kind: SuggestedCardKind) -> &'static str {
    match kind {
        SuggestedCardKind::SingleLine => Label::KindLine.text(),
        SuggestedCardKind::Multiline => Label::KindMultiline.text(),
        SuggestedCardKind::Cloze => Label::KindCloze.text(),
    }
}

/// `3200` as `3,200` in English and `3.200` in Spanish.
pub fn number(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(group_separator());
        }
        out.push(digit);
    }
    out
}

/// "Selection · 420 chars" or "Note · 3,200 chars".
pub fn context_size(selection: bool, chars: usize) -> String {
    let count = number(chars);
    match (active(), selection) {
        (Lang::En, true) => format!("Selection · {count} chars"),
        (Lang::En, false) => format!("Note · {count} chars"),
        (Lang::Es, true) => format!("Selección · {count} caracteres"),
        (Lang::Es, false) => format!("Nota · {count} caracteres"),
    }
}

pub fn signed_in_as(who: &str) -> String {
    match active() {
        Lang::En => format!("Signed in as {who}"),
        Lang::Es => format!("Sesión iniciada como {who}"),
    }
}

pub fn include_card(index: usize) -> String {
    match active() {
        Lang::En => format!("Include card {}", index + 1),
        Lang::Es => format!("Incluir tarjeta {}", index + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;

    #[test]
    fn every_label_has_text_in_both_languages() {
        for label in Label::ALL {
            assert!(!label.en().is_empty(), "{label:?}");
            assert!(!label.es().is_empty(), "{label:?}");
        }
    }

    #[test]
    fn numbers_and_errors_follow_the_active_language() {
        i18n::set(core_config::Language::En);
        assert_eq!(number(3200), "3,200");
        assert_eq!(number(999), "999");
        assert_eq!(number(1_234_567), "1,234,567");
        assert_eq!(context_size(true, 420), "Selection · 420 chars");
        assert!(error(&AiError::Network("secret detail".into())).contains("connection"));
        assert!(!error(&AiError::BadRequest("token sk-abc".into())).contains("sk-abc"));
        i18n::set(core_config::Language::Es);
        assert_eq!(number(3200), "3.200");
        assert_eq!(context_size(false, 3200), "Nota · 3.200 caracteres");
        assert_eq!(Label::SignIn.text(), "Iniciar sesión con ChatGPT");
        i18n::set(core_config::Language::En);
    }

    #[test]
    fn new_errors_have_their_own_provider_neutral_messages() {
        i18n::set(core_config::Language::En);
        let errors = [
            AiError::ContextTooLong,
            AiError::ModelNotFound,
            AiError::ServerUnavailable,
            AiError::ToolLoopLimit,
        ];
        let messages: Vec<String> = errors.iter().map(error).collect();
        for (index, message) in messages.iter().enumerate() {
            assert_ne!(message, Label::ErrGeneric.text());
            assert_ne!(message, Label::ErrBadRequest.text());
            assert!(!messages[..index].contains(message), "{message}");
        }
        for error_value in [
            AiError::Unauthorized,
            AiError::QuotaExceeded,
            AiError::Network(String::new()),
            AiError::BadRequest(String::new()),
            AiError::Parse(String::new()),
            AiError::ServerUnavailable,
        ] {
            assert!(!error(&error_value).contains("ChatGPT"), "{error_value:?}");
        }
        i18n::set(core_config::Language::Es);
        assert!(error(&AiError::ToolLoopLimit).contains("pasos"));
        assert!(!error(&AiError::Unauthorized).contains("ChatGPT"));
        i18n::set(core_config::Language::En);
    }

    #[test]
    fn helpers_follow_the_active_language() {
        i18n::set(core_config::Language::En);
        assert_eq!(mode_label(AiMode::Agent), "Agent");
        assert_eq!(pedagogy_label(AiPedagogy::SocraticTutor), "Socratic tutor");
        assert_eq!(grade_label(GradeLevel::Partial), "Partial");
        assert_eq!(tool_label("search_vault"), "Searching the vault");
        assert_eq!(tool_label("grade_student_answer"), "Preparing a proposal");
        assert_eq!(tool_label("rm_rf"), "Using a tool");
        assert_eq!(step_progress(2, 8), "Step 2 of 8");
        assert_eq!(
            folder_progress(3, 1200, "A/B.md"),
            "Note 3 of 1,200 · A/B.md"
        );
        assert_eq!(
            skipped_cards_note(1),
            "1 card was skipped because it was not a valid flashcard."
        );
        assert!(skipped_cards_note(2).starts_with("2 cards"));
        assert_eq!(sessions_cleared(3), "Cleared 3 local AI chats.");
        assert_eq!(hint_button(1, 3), "Show hint (1/3)");
        assert_eq!(hint_button(5, 3), "Show hint (3/3)");
        assert_eq!(hint_button(0, 0), "Show hint");
        assert_eq!(create_gap_cards_label(1), "Create 1 flashcard from my gaps");
        assert_eq!(create_gap_cards_label(0), "Create flashcards from my gaps");
        for tool in AgentToolName::ALL {
            assert_ne!(
                tool_label(tool.as_str()),
                Label::ToolUnknown.text(),
                "{tool:?}"
            );
        }

        i18n::set(core_config::Language::Es);
        assert_eq!(mode_label(AiMode::Ask), "Preguntar");
        assert_eq!(
            pedagogy_label(AiPedagogy::ExamCoach),
            "Entrenador de examen"
        );
        assert_eq!(grade_label(GradeLevel::Insufficient), "Insuficiente");
        assert_eq!(step_progress(1, 16), "Paso 1 de 16");
        assert_eq!(folder_progress(1, 2, "x.md"), "Nota 1 de 2 · x.md");
        assert_eq!(sessions_cleared(1), "Se borró 1 chat de IA local.");
        assert_eq!(
            sessions_cleared(0),
            "No había chats de IA locales para borrar."
        );
        assert_eq!(hint_button(2, 4), "Mostrar pista (2/4)");
        assert_eq!(create_gap_cards_label(3), "Crear 3 tarjetas de mis lagunas");
        assert_eq!(
            skipped_cards_note(4),
            "Se omitieron 4 tarjetas porque no eran válidas."
        );
        i18n::set(core_config::Language::En);
    }
}
