# Margen AI: Auditoría, Arquitectura Agéntica Nativa y Mejoras Pedagógicas

> **Estado:** Implementado en la rama `feat/ai-agentic-overhaul` (Waves 0–3 completas). Este documento conserva la auditoría original (sección 1, que describe el código *anterior* al overhaul) y el plan por oleadas como registro de diseño. La referencia vigente está en [`architecture.md`](architecture.md#ai-assistant-optional-desktop) (núcleo `core-ai`, worker, tools, permisos, sesiones y configuración `[ai]`) y en [`study.md`](study.md#studying-with-ai) (flujos pedagógicos de Study Mode). Expande el alcance P2 de `docs/prd.md` preservando sus principios: Markdown como fuente de verdad, `core-ai` libre de Rune y compatible con `wasm32-unknown-unknown`, privacidad opt-in con aprobación explícita de escrituras, localización EN/ES y UI sin bloqueos.

---

## 1. Auditoría de la Implementación Actual

### A. Core y Protocolo (`crates/core-ai`, `crates/core-config`)

1. **Sin tool calling ni loop agéntico** (`crates/core-ai/src/provider.rs:36-47`, `crates/core-ai/src/openai.rs:110-232`):
   - `ChatRequest` solo soporta `messages: Vec<ChatMessage>` y `json_schema`.
   - `OpenAiSiwcClient::stream_chat` y `decode_event` solo procesan `response.output_text.delta` y `response.completed`, ignorando `response.output_item.added`, `response.function_call_arguments.delta/done`, `response.output_item.done`, `response.reasoning_summary_text.delta` y `usage`.
   - El asistente no puede buscar en el vault, leer notas enlazadas, inspeccionar tags/backlinks, consultar FSRS/exámenes ni emitir propuestas estructuradas de edición.

2. **Inyección de contexto defectuosa y desperdiciada** (`crates/core-ai/src/tasks.rs:98-139`, `crates/core-ai/src/context.rs:1-70`, `apps/margen/src/ai/shell.rs:385-430`):
   - `chat_request()` antepone `"Note context:\n{context}"` como primer mensaje **antes** de todo el historial. Cambiar de nota o editarla muta el prefijo de la conversación, rompe el *prompt caching* y confunde turnos anteriores.
   - `NoteContextInput.backlink_snippets` existe en `core-ai/src/context.rs` pero `apps/margen/src/ai/shell.rs:426` siempre pasa `Vec::new()`.
   - `ai_disclosure()` (`shell.rs:397`) estima el tamaño del header con `path.chars().count() * 2 + 12`, distinto al formato real de `build_note_context`.
   - **Bug de localización en Quick Actions:** `quick_action_request()` descarta el historial y `AiUi::begin()` (`apps/margen/src/ai/mod.rs:158-170`) empuja el prompt interno en inglés (`"Summarize the note context..."`) directamente a la burbuja visible del usuario incluso con la app en español.

3. **Validación "todo o nada" en flashcards** (`crates/core-ai/src/tasks.rs:190-202`):
   - `parse_flashcards_response` usa `card.to_study_markdown()?` en un bucle: si 1 sola tarjeta de 15 tiene una línea en blanco en un `multiline` o dos huecos en un `cloze`, aborta y descarta **todas** las tarjetas (y en modo carpeta pierde todo el lote).

4. **Errores demasiado opacos y acoplamiento a ChatGPT** (`crates/core-ai/src/openai.rs:234-265`, `crates/core-ai/src/error.rs:16-31`, `crates/core-config/src/settings.rs:536-565`):
   - `map_error` colapsa todo `400/403/422` y `5xx` a `BadRequest("")` / `Network("")` sin clasificar `context_length_exceeded`, `model_not_found` ni `502/503`.
   - `AiError::Display` hardcodea `"ChatGPT"` en todos los variants.
   - `AiProvider` depende directamente de `&AiCredential` (OAuth SIWC + `PLAN_SCOPE`), bloqueando API keys y Ollama previstos en el PRD.

5. **Ordenamiento alfabético de modelos** (`crates/core-ai/src/openai.rs:106`, `apps/margen/src/ai/shell.rs:289-297`):
   - `list_models` ordena alfabéticamente por `id` y `ai_pick_default_model` toma `models.first()`, pudiendo elegir automáticamente un modelo viejo o inadecuado.

### B. Worker, Concurrencia y Estado (`apps/margen/src/ai/worker.rs`, `mod.rs`, `shell.rs`, `folder.rs`)

6. **Thread OS + Tokio runtime + Reqwest Client nuevos por cada operación** (`apps/margen/src/ai/worker.rs:32-52, 104, 166, 179`):
   - Cada mensaje o refresh crea un hilo del SO, un `tokio::runtime` entero y 1 o 2 `ReqwestHttp::new()` sin reutilizar conexiones HTTP/2 ni almacén TLS.

7. **Race condition en `ai_sign_out`** (`apps/margen/src/ai/shell.rs:324-331`, `apps/margen/src/ai/mod.rs:149-152, 193-203`):
   - Si hay una operación en vuelo, `ai_cancel()` marca `cancelling = true` pero deja `active = Some(...)`. La línea siguiente `self.ai_dispatch(AiEffect::SignOut)` falla `ui.begin()` porque `is_busy()` sigue en `true` y **descarta silenciosamente el cierre de sesión**.

8. **Sin retry en 401 expirado ni backoff en 429** (`apps/margen/src/ai/worker.rs:88-113, 177-179`):
   - Un `401` inesperado durante la petición no intenta un refresh+retry único; falla y limpia `self.models`.
   - `retry_after_secs` se parsea en `openai.rs:255` pero nunca se usa para reintento acotado en `429`.

9. **Generación por carpeta ciega y frágil** (`apps/margen/src/ai/worker.rs:275-310`, `apps/margen/src/ai/folder.rs:43-46`):
   - Sin eventos de progreso (`Nota i/N`), sin entrega incremental de tarjetas, y cualquier error en una nota descarta todo el trabajo previo.
   - `under_folder` no permite la raíz del vault (`""`) ni filtrado por `#tag`.

10. **Conversaciones efímeras y sin ventana de historial** (`apps/margen/src/ai/mod.rs:135, 289-306`, `apps/margen/src/ai/shell.rs:525-537`):
    - Un único `Vec<ChatTurn>` en RAM; no persiste sesiones locales en `.app/local/ai-sessions/`.
    - `chat_history()` envía todos los turnos sin límite de caracteres hasta romper el contexto del modelo.

### C. UI, Rendimiento y Sensación Nativa (`apps/margen/src/ai/view.rs`, `shell.rs`, `rightpanel.rs`, `notes_ops.rs`)

11. **Respuestas renderizadas como texto plano** (`apps/margen/src/ai/view.rs:887-895`):
    - Usa `text(turn.response.clone())` en vez de renderizar Markdown (títulos, negrita, código con resaltado y botón Copiar/Insertar, tablas, LaTeX, callouts, Mermaid y `[[wikilinks]]` clickables) a pesar de tener `core-markdown` y `apps/margen/src/reading.rs`.

12. **Re-parseo de flashcards a 60fps dentro de `view()`** (`apps/margen/src/ai/view.rs:756-759`):
    - Llama `proposal.card.to_study_markdown()` en cada frame por cada propuesta, ejecutando `core_study::extract` en el hilo de render.

13. **Ergonomía de chat limitada** (`apps/margen/src/ai/view.rs:383-465, 841-964`):
    - Composer `.single_line()` sin soporte multilínea (`Shift+Enter`).
    - Sin auto-scroll durante streaming.
    - Sin botones **Copiar** (`tx.copy_then`), **Regenerar** ni **Reintentar** (los errores dejan una burbuja de usuario huérfana).
    - El botón de modelo en el header tiene chevron de dropdown pero teletransporta al modal de Settings.
    - Bloque `top` fijo de ~200px (header + contexto + 3 filas de Quick Actions) robando altura incluso durante conversaciones largas.
    - `spinner_dot` estático sin animación.
    - Input de carpeta manual sin selector/autocompletado.

14. **Integración poco nativa con la shell y el editor**:
    - `ai_insert_turn` (`shell.rs:549-591`) solo añade al final del archivo (`body.len()`), sin reemplazar selección, insertar en cursor ni previsualizar diff.
    - Sin `@` menciones de notas/carpetas/`#tags` ni `/` slash commands en el composer.
    - Sin barra inline en el editor (`Mod+K`), sin atajos por defecto (`Mod+Shift+A` y `Mod+K` están libres en `core-config/src/keys.rs`), sin menú contextual para notas en el explorador ni en el editor, y sin indicador de actividad en status bar / ribbon.
    - Comandos duplicados/hardcodeados en inglés en `shell.rs:157-187` y desincronizados con `i18n.rs:125-127, 756-760`.

---

## 2. Arquitectura Objetivo: IA Agéntica Nativa + Pedagogía de Alto Impacto

### A. Modos, Permisos y Seguridad
- **Modos explícitos:** `Preguntar` (Ask: solo chips de contexto visibles) vs `Agente` (Agent: loop multi-paso hasta `max_agent_steps`, default 8, cancelable al instante).
- **Estilos pedagógicos (`PedagogyMode`):** `Standard` (Asistente), `SocraticTutor` (Tutor socrático: pistas progresivas, no regala la respuesta), `Feynman` (valida explicación propia contra tus apuntes) y `ExamCoach` (simulacro oral/escrito con rúbrica).
- **Permisos en 2 niveles:**
  - *Tools de solo lectura* (sobre snapshot inmutable `Arc<Index>` + buffers dirty + snapshot de Study): corren en el worker con traza visible colapsable y auditoría de metadatos en `.app/local/ai-log.jsonl` (toggle en Settings `allow_vault_reads`).
  - *Tools de escritura* (`propose_edit_note`, `propose_create_note`, `propose_flashcards`, `propose_quiz_question`, `grade_student_answer`): **nunca escriben silenciosamente**; generan Tarjetas de Propuesta/Diff que requieren confirmación explícita.
  - Aplicar ediciones sobre notas abiertas usa `TextEdit::undo_group` (reversible con `Ctrl+Z`); sobre notas cerradas usa `Workspace::write_note_if` en `notes_ops.rs` con validación de conflictos.

### B. Catálogo de Tools del Agente (`crates/core-ai/src/tools.rs`)
1. `search_vault(query, limit)` — búsqueda full-text/operadores vía `core-index`.
2. `read_note(path, start_line?, max_lines?)` — lectura numerada y acotada (priorizando buffers dirty).
3. `list_folder(path?, recursive?)` — exploración del árbol (incluye raíz `""`).
4. `get_links(path)` — backlinks con snippets, enlaces salientes y enlaces sin resolver.
5. `list_tags(prefix?)` — catálogo de tags y conteos.
6. `get_study_overview(exam_id_or_scope?)` — estado FSRS: vencidas, nuevas, maduras, retención, **notas/tarjetas más falladas (`Again`)**, exámenes próximos con alerta de ritmo y notas sin flashcards.
7. `get_existing_cards(path)` — flashcards actuales de una nota/carpeta vía `core-study` para evitar duplicados.
8. `propose_edit_note(path, old_text, new_text, rationale)` — edición quirúrgica validada con diff unificado.
9. `propose_create_note(path, content, rationale)` — creación de nota Markdown validada.
10. `propose_flashcards(source_path, cards[])` — sugerencia de flashcards atómicas validadas individualmente con `core-study`.
11. `propose_quiz_question(question, source_paths[], hints[], rubric_points[])` — pregunta interactiva de práctica activa / examen abierto con pistas progresivas.
12. `grade_student_answer(score_level, strengths[], gaps[], citations[], suggested_cards[])` — evaluación con rúbrica estructurada, `[[wikilinks]]` a las notas fuente y botón de 1 clic para convertir las lagunas en flashcards.

### C. Mejoras Pedagógicas Nativas para el Estudiante
1. **"Explicar con IA" (`e`) dentro de la sesión de repaso (Study Mode):** al revelar una tarjeta o fallarla (`Again`), abre el panel lateral con la tarjeta y el contexto exacto de su nota fuente, explica el concepto con analogías y permite proponer una mejora de la tarjeta si era ambigua.
2. **Diagnóstico de puntos débiles guiado por FSRS:** desde el Exam Planner / Study Hub y el estado vacío del panel IA, botones directos *"Practicar puntos débiles con IA"* y *"Simulacro oral con IA"* que inspeccionan `reviews.jsonl` y `exams.jsonl`.
3. **Triaje de exámenes atrasados:** cuando un `ExamPlan` tiene advertencia de ritmo, la IA analiza el alcance del examen y recomienda qué notas priorizar (`priority_notes`) o qué temas no tienen cobertura de flashcards (`/cobertura`).
4. **Tutor Socrático (`/tutor`) y Modo Feynman (`/feynman`):** aprendizaje activo con pistas progresivas y contraste contra las propias notas del vault.
5. **Simulacro de Examen Abierto con Rúbrica (`/quiz` / `/examen`):** pregunta aplicada → respuesta del estudiante → tarjeta de rúbrica visual (aciertos, lagunas con `[[wikilinks]]`, botón *"Crear flashcards de mis lagunas"*).
6. **Limpieza y estructuración de apuntes de clase (`/ordenar` o `Mod+K`):** ordena jerarquía, sugiere `[[wikilinks]]` reales verificados en el índice y propiedades YAML, todo como Diff Card con `Ctrl+Z`.
7. **Flashcards inteligentes sin duplicados:** lee tarjetas existentes con `core-study` antes de pedir nuevas, aplica reglas de atomicidad pedagógica, soporta validación resiliente por tarjeta (sin perder el lote) y permite elegir destino (`AI Flashcards.md` o insertar en la nota actual).
8. **Autoevaluación y esquemas visuales (`/autoevaluar`, `/esquema`):** genera callouts `> [!question]- Autoevaluación` o diagramas Mermaid que Margen ya renderiza nativamente (tanto en notas como en el chat).

### D. Experiencia Nativa en Rune
- **Header compacto del panel:** dropdown inline de Modelos, switch `Preguntar / Agente`, selector de estilo pedagógico (`Asistente / Tutor / Feynman / Examen`), historial de sesiones persistidas en `.app/local/ai-sessions/` y botón `+ Nuevo chat`.
- **Markdown rico en el chat:** `core_markdown::parse` con caché AST por turno, bloques de código con *Copiar* / *Insertar*, tablas, callouts, LaTeX, Mermaid y `[[wikilinks]]` clickables.
- **Composer multilínea:** `Enter` envía, `Shift+Enter` nueva línea, `↑` recupera último prompt, `Esc` cancela o vuelve al editor; fila de **Context Chips** (nota/selección + toggle backlinks + adjuntos `@`); popups flotantes nativos `@` (notas/carpetas/`#tags`) y `/` (slash commands).
- **Auto-scroll inteligente** durante streaming + píldora *"Ir al final"* si el usuario scrolleó arriba.
- **Barra AI Inline en el editor (`Mod+K`):** popover anclado al cursor/selección con instrucciones rápidas, diff preview inline, `Enter` aplica con undo en 1 paso, `Esc` descarta, *"Seguir en el panel"* transfiere la sesión.
- **Integración en toda la shell:** atajos por defecto (`Mod+Shift+A`, `Mod+K`), menú contextual en notas y carpetas del explorador y selección del editor, indicador de actividad en status bar, acceso en ribbon cuando `[ai].enabled` está activo, y soporte multi-proveedor (`ChatGPT Sign-In`, `OpenAI API Key`, `Ollama`).

---

## 3. Plan de Ejecución Paralela por Oleadas (Subagentes)

### Wave 0 — Contratos Core y Protocolo Agéntico (Base bloqueante)
- **Agent 0A (`crates/core-ai`, `crates/core-config`):**
  - `provider.rs`: `ToolDefinition`, `ToolCall`, `ToolResult`, `InputItem`, `StreamEvent` enriquecido, `ProviderAuth`.
  - `openai.rs` + `ollama.rs`: Responses API con tools/reasoning/usage, clasificación de errores (`ContextTooLong`, `ModelNotFound`, `ServerUnavailable`, `ToolLoopLimit`), ranking inteligente de modelos, soporte `OpenAiApiKey` y `Ollama` sobre `HttpClient` (wasm-safe).
  - `tools.rs`: catálogo de 12 tools tipadas con JSON Schemas estrictos.
  - `pedagogy.rs`: prompts y contratos tipados para `PedagogyMode`, rúbricas de evaluación (`QuizQuestion`, `StudentGrade`), deduplicación y reglas de atomicidad de flashcards.
  - `agent.rs`: loop agéntico puro async `run_agent_turn` sobre `AiProvider` + `ToolExecutor` con cancelación y límite de pasos.
  - `tasks.rs` & `context.rs`: contexto por turno sin mutar prefijo de historial, `backlink_snippets`, recorte por límites de línea, `parse_flashcards_resilient`.
  - `core-config`: nuevos campos `[ai]` (`provider`, `mode`, `pedagogy`, `allow_vault_reads`, `max_agent_steps`, `base_url`, `flashcard_target`) y hotkeys `OPEN_AI` (`Mod+Shift+A`), `AI_INLINE` (`Mod+K`), `AI_NEW_CHAT`, `AI_TOGGLE_MODE`.
  - **Gate:** `cargo test -p core-ai -p core-config` + `cargo check -p core-ai -p core-config --target wasm32-unknown-unknown`.

### Wave 1 — Motor, Tools, Renderizado y Config UI (4 Subagentes en paralelo)
- **Agent 1A (`apps/margen/src/ai/worker.rs`, `storage.rs`, `sessions.rs`):**
  - `AiWorker` persistente (1 hilo, 1 Tokio runtime, 1 `ReqwestHttp` pooled), cancelación por `request_id`, cola de `SignOut`, auto-refresh+retry en `401`, retry acotado con `Retry-After` en `429`, streaming de progreso y chunks en `folder_cards`, soporte `ProviderAuth` (ChatGPT OAuth, OpenAI API Key, Ollama), auditoría de tool calls y persistencia local de sesiones en `.app/local/ai-sessions/`.
- **Agent 1B (`apps/margen/src/ai/tools.rs`, `diff.rs`):**
  - `VaultSnapshot` (sobre `Arc<Index>`, buffers dirty y resumen Study/FSRS) + `VaultToolExecutor` con las 7 tools de lectura y validación de las 5 tools de propuesta.
  - `diff.rs`: validación exacta de `old_text`, generación de hunks unificados (`DiffHunk`/`DiffLine`) y validación segura de creación de notas.
- **Agent 1C (`apps/margen/src/ai/markdown.rs`, `proposals.rs`):**
  - Renderizador Markdown del chat con caché AST (`MarkdownCache`), bloques de código con Copiar/Insertar, Mermaid, tablas, callouts, LaTeX y `[[wikilinks]]` clickables.
  - Componentes nativos: traza agéntica colapsable, tarjetas de Diff/Nueva Nota, tarjeta de Pregunta Interactiva con pistas progresivas, tarjeta de Rúbrica de Quiz con botón *"Crear flashcards de mis lagunas"*, tarjetas de Flashcards con markdown precacheado y indicador animado respetando `MotionPreference`.
- **Agent 1D (`apps/margen/src/ai/strings.rs`, `icons.rs`, `i18n.rs`, `settings/ai.rs`):**
  - Localización EN/ES completa y unificada (comandos, modos, pedagogía, errores, tools, sesiones, barra inline).
  - Nuevos íconos SVG en `icons.rs`.
  - Settings → AI actualizado (proveedor ChatGPT / API Key / Ollama, modo Agente y permisos, pasos máximos, destino de flashcards, limpieza de sesiones).

### Wave 2 — Estado, Panel Nativo, Barra Inline y Study Integration (3 Subagentes en paralelo)
- **Agent 2A (`apps/margen/src/ai/mod.rs`, `shell.rs`, `mentions.rs`, `folder.rs`, `cards.rs`, `notes_ops.rs`):**
  - Reducer `AiUi` multi-sesión, `pending_sign_out`, traza de pasos, propuestas tipadas, ventana de historial, precacheo de flashcards, destino configurable (`AI Flashcards.md` o nota actual).
  - `mentions.rs`: popups `@` (notas/carpetas/`#tags`) y `/` (slash commands generales y pedagógicos).
  - `shell.rs` + `notes_ops.rs`: `backlink_snippets` reales, cálculo exacto de `ai_disclosure()`, acciones de selección/cursor/copia/regenerar/reintentar, aplicación de diffs (vía `TextEdit::undo_group` o `LibraryJob::ApplyAiEdit`/`CreateAiNote` con `write_note_if`), y autocompletado/raíz/tags en `folder.rs`.
- **Agent 2B (`apps/margen/src/ai/view.rs`):**
  - Panel de IA completamente rediseñado: header con dropdown inline de modelos, switch Ask/Agent, selector pedagógico, historial de sesiones, estado vacío contextual (incluyendo puntos débiles de exámenes), canvas con auto-scroll inteligente, tarjetas ricas de Wave 1C, composer multilínea con Context Chips y popups `@` / `/`, y formulario de carpeta con progreso en vivo.
- **Agent 2C (`apps/margen/src/ai/inline.rs`, `study/mod.rs`, `study/view.rs`, `editor_view.rs`, `sidebar.rs`, `rightpanel.rs`, `ribbon.rs`, `statusbar.rs`, `main.rs`):**
  - Barra inline `Mod+K` en el editor con diff preview y `undo_group`.
  - Integración pedagógica nativa en Study Mode: acción `e` (*"Explicar con IA"*) en la tarjeta de repaso + botones *"Practicar puntos débiles con IA"* y *"Simulacro oral con IA"* en el Exam Planner.
  - Menús contextuales de IA en notas/carpetas del explorador y selección del editor; indicador de actividad en status bar; acceso en ribbon cuando IA está habilitada; atajos y registro de comandos en `main.rs`.

### Wave 3 — Verificación Integral, Escenas Headless y Documentación (2 Subagentes en paralelo)
- **Agent 3A (`apps/margen/src/ai/tests.rs`, `apps/margen/src/ai/ui_tests.rs`, escenas en `main.rs`):**
  - Tests unitarios y de integración de worker, `SignOut` concurrente, 401/429, sesiones, tools, diffs, pedagogía/rúbricas y deduplicación de flashcards.
  - Tests headless Rune (`ui_tests.rs`) para todos los flujos nuevos y navegación por teclado.
  - Escenas headless (`ai-panel`, `ai-agent`, `ai-quiz`, `ai-cards`, `ai-inline`, `ai-folder`) verificadas con `--snap` y `--tree`.
- **Agent 3B (`docs/architecture.md`, `docs/study.md`, `docs/ai-agentic-overhaul.md`):**
  - Verificación completa: `cargo test --workspace`, `cargo check --target wasm32-unknown-unknown` de los crates core, `cargo clippy --workspace --all-targets`, `cargo fmt --check`.
  - Actualización de `docs/architecture.md`, `docs/study.md` y del estado de este documento.
