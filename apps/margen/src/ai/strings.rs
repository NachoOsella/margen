//! English and Spanish text for the AI panel and the AI settings page.
//!
//! Every helper reads the active language at call time. Worker errors are localized here, on the
//! UI thread, and never include provider detail strings, which may echo request content.

use core_ai::{AiError, SuggestedCardKind};

use crate::i18n::{Lang, active, group_separator};

macro_rules! labels {
    ($($variant:ident => $en:literal, $es:literal;)*) => {
        /// One label of the AI panel.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    Intro => "Ask about the open note, summarize it or turn it into flashcards with your ChatGPT plan. No API key needed.",
        "Preguntá sobre la nota abierta, resumila o convertila en tarjetas con tu plan de ChatGPT. No necesitás una clave de API.";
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
    QuickActions => "Quick actions", "Acciones rápidas";
    NoteRequired => "Open a note and include its context to use quick actions.",
        "Abrí una nota e incluí su contexto para usar las acciones rápidas.";
    Proposals => "Suggested flashcards", "Tarjetas sugeridas";
    AddTag => "Add #flashcards tag so Study mode detects these cards",
        "Agregar etiqueta #flashcards para que Modo Estudio detecte estas tarjetas";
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
    EnableHelp => "Show the assistant and allow requests to ChatGPT from this vault.",
        "Muestra el asistente y permite pedidos a ChatGPT desde esta bóveda.";
    Disabled => "AI is turned off for this vault.", "La IA está desactivada en esta bóveda.";
    TurnOn => "Turn on AI", "Activar IA";
    Assistant => "Assistant", "Asistente";
    Privacy => "Privacy", "Privacidad";
    PrivacyNote => "AI is opt-in. Margen sends nothing in the background: note text only leaves your device when you press Send or a quick action, and the context bar shows exactly what goes. Every request uses store: false, so ChatGPT does not keep it. Margen logs request metadata (model, action, note path and character count, never the text) to .app/local/ai-log.jsonl, which is never synced.",
        "La IA es opcional. Margen no envía nada en segundo plano: el texto de una nota solo sale de tu dispositivo cuando tocás Enviar o una acción rápida, y la barra de contexto muestra exactamente qué se envía. Cada pedido usa store: false, así que ChatGPT no lo guarda. Margen registra los metadatos del pedido (modelo, acción, ruta de la nota y cantidad de caracteres, nunca el texto) en .app/local/ai-log.jsonl, que nunca se sincroniza.";
    Reconnect => "Reconnect", "Reconectar";
    ChooseModel => "Choose a model in AI settings to start.", "Elegí un modelo en Ajustes de IA para empezar.";
    InsertedText => "Inserted into the note.", "Insertado en la nota.";
    NoteChanged => "The note these cards came from is no longer active. Open it to insert them.",
        "La nota de la que salieron estas tarjetas ya no está activa. Abrila para insertarlas.";
    NoEditor => "Open the note in the editor to insert text.", "Abrí la nota en el editor para insertar texto.";
    KindLine => "Q&A", "P&R";
    KindMultiline => "Multiline", "Multilínea";
    KindCloze => "Cloze", "Huecos";
    ErrUnauthorized => "Your ChatGPT session expired or was revoked. Sign in again.",
        "Tu sesión de ChatGPT venció o fue revocada. Volvé a iniciar sesión.";
    ErrQuota => "You reached your ChatGPT plan's usage limit. Try again later or check your plan.",
        "Alcanzaste el límite de uso de tu plan de ChatGPT. Probá más tarde o revisá tu plan.";
    ErrRate => "Too many requests. Wait a moment and try again.",
        "Demasiados pedidos. Esperá un momento y volvé a intentar.";
    ErrNetwork => "Could not reach ChatGPT. Check your connection.",
        "No se pudo conectar con ChatGPT. Revisá tu conexión.";
    ErrBadRequest => "ChatGPT rejected the request.", "ChatGPT rechazó el pedido.";
    ErrParse => "ChatGPT returned a response Margen could not read.",
        "ChatGPT devolvió una respuesta que Margen no pudo leer.";
    ErrGeneric => "The AI operation could not be completed.", "No se pudo completar la operación de IA.";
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
        AiError::Cancelled | AiError::InvalidState(_) => Label::ErrGeneric.text().to_owned(),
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

pub fn insert_cards(count: usize) -> String {
    match (active(), count) {
        (Lang::En, 1) => "Insert 1 card into note".to_owned(),
        (Lang::En, n) => format!("Insert {n} cards into note"),
        (Lang::Es, 1) => "Insertar 1 tarjeta en la nota".to_owned(),
        (Lang::Es, n) => format!("Insertar {n} tarjetas en la nota"),
    }
}

pub fn inserted_cards(count: usize) -> String {
    match (active(), count) {
        (Lang::En, 1) => "Inserted 1 card. Study mode will pick it up.".to_owned(),
        (Lang::En, n) => format!("Inserted {n} cards. Study mode will pick them up."),
        (Lang::Es, 1) => "Se insertó 1 tarjeta. Modo Estudio la va a detectar.".to_owned(),
        (Lang::Es, n) => format!("Se insertaron {n} tarjetas. Modo Estudio las va a detectar."),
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
}
