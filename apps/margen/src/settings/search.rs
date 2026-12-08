//! The global settings search: one index over every page, matched without hunting through tabs.
//!
//! A row types into the rail's field, the content column lists the matching settings grouped by
//! page, and picking one opens its page and puts the keyboard on the control itself.

use rune::{El, Tx, col, el, icon, row, text};

use crate::State;
use crate::ai::strings::Label;
use crate::i18n::{self, Lang, Msg, t};
use crate::icons;
use crate::settings::Page;
use crate::settings::pages;
use crate::settings::palette::Section as PaletteSection;
use crate::theme::Theme;

/// One searchable setting.
#[derive(Clone)]
pub(super) struct Hit {
    pub page: Page,
    /// The group the row sits under, shown as its context line.
    pub group: Msg,
    pub label: String,
    /// A unique row id, derived from the focus target.
    pub id: String,
    /// The control that takes focus after the jump.
    pub focus: String,
    /// Alternative words, in both languages: `colour`, `paleta`, `shortcut`, `atajo`.
    pub keywords: &'static str,
    /// The Appearance sub-page the row lives on, when it is not the gallery.
    pub studio: Option<PaletteSection>,
}

/// The trimmed query the rail field holds.
pub(super) fn query(state: &State) -> String {
    state.settings.search.text.trim().to_lowercase()
}

fn entry(page: Page, group: Msg, label: Msg, focus: &'static str, keywords: &'static str) -> Hit {
    Hit {
        page,
        group,
        label: t(label).to_owned(),
        id: focus.trim_start_matches("settings:").to_owned(),
        focus: focus.to_owned(),
        keywords,
        studio: None,
    }
}

/// A row of Settings → AI, whose labels live in the AI catalog rather than `Msg`.
fn ai_entry(label: Label, focus: &'static str, keywords: &'static str) -> Hit {
    Hit {
        page: Page::Ai,
        group: Msg::AiSettingsAssistant,
        label: label.text().to_owned(),
        id: focus.trim_start_matches("settings:").to_owned(),
        focus: focus.to_owned(),
        keywords,
        studio: None,
    }
}

/// The AI page's provider, agent, study and privacy rows. A field another provider hides takes
/// the keyboard to the provider choice instead, which reveals it.
fn ai_entries(state: &State) -> Vec<Hit> {
    let provider = state.settings.config.ai.provider.trim();
    let provider_focus = "settings:dropdown:ai-provider";
    let key_focus = if provider == "openai" {
        "settings:text:ai-api-key"
    } else {
        provider_focus
    };
    let url_focus = if matches!(provider, "openai" | "ollama") {
        "settings:text:ai-base-url"
    } else {
        provider_focus
    };
    vec![
        ai_entry(
            Label::Provider,
            provider_focus,
            "ai, ia, provider, proveedor, chatgpt, openai, ollama, api, local",
        ),
        ai_entry(
            Label::ApiKey,
            key_focus,
            "ai, ia, api key, clave, token, openai, secret, secreto",
        ),
        ai_entry(
            Label::BaseUrl,
            url_focus,
            "ai, ia, server, url, servidor, endpoint, ollama, local, base url",
        ),
        ai_entry(
            Label::DefaultMode,
            "settings:dropdown:ai-mode",
            "ai, ia, mode, modo, ask, agent, preguntar, agente",
        ),
        ai_entry(
            Label::PedagogyLabel,
            "settings:dropdown:ai-pedagogy",
            "ai, ia, study style, pedagogy, tutor, socratic, feynman, exam coach, estilo de estudio, pedagogia, socratico, examen",
        ),
        ai_entry(
            Label::AllowVaultReads,
            "settings:toggle:ai-allow-vault-reads",
            "ai, ia, vault reads, tools, permissions, lectura, boveda, herramientas, permisos, privacy, privacidad",
        ),
        ai_entry(
            Label::MaxAgentSteps,
            "settings:slider:ai-max-agent-steps",
            "ai, ia, agent steps, limit, pasos, agente, limite",
        ),
        ai_entry(
            Label::FlashcardTarget,
            "settings:dropdown:ai-flashcard-target",
            "ai, ia, flashcards, cards, destination, tarjetas, destino, ai flashcards.md, nota actual",
        ),
        ai_entry(
            Label::ClearSessions,
            "settings:ai:clear-sessions",
            "ai, ia, chats, sessions, history, clear, delete, sesiones, historial, borrar, privacy, privacidad",
        ),
    ]
}

fn typography(
    page: Page,
    group: Msg,
    label: Msg,
    focus: &'static str,
    keywords: &'static str,
) -> Hit {
    Hit {
        studio: Some(PaletteSection::Typography),
        ..entry(page, group, label, focus, keywords)
    }
}

fn themes(page: Page, group: Msg, label: Msg, focus: &'static str, keywords: &'static str) -> Hit {
    Hit {
        studio: Some(PaletteSection::Themes),
        ..entry(page, group, label, focus, keywords)
    }
}

/// Every setting the search can reach, in page order.
pub(super) fn index(state: &State) -> Vec<Hit> {
    let view_focus = match state.settings.config.editor.view_mode {
        core_config::ViewMode::Source => "settings:view-mode:source",
        core_config::ViewMode::Live => "settings:view-mode:live",
        core_config::ViewMode::Reading => "settings:view-mode:reading",
    };
    let motion_focus = match state.settings.config.appearance.motion {
        core_config::MotionPreference::Full => "settings:motion:full",
        core_config::MotionPreference::Reduced => "settings:motion:reduced",
        core_config::MotionPreference::Off => "settings:motion:off",
    };
    let mut hits = vec![
        entry(
            Page::General,
            Msg::SettingsDefaults,
            Msg::DefaultViewRow,
            view_focus,
            "view, editor, vista, editor",
        ),
        entry(
            Page::General,
            Msg::SettingsDefaults,
            Msg::Language,
            "settings:dropdown:language",
            "language, locale, idioma, lengua",
        ),
        entry(
            Page::General,
            Msg::SettingsVault,
            Msg::VaultFolder,
            "settings:nav:general",
            "vault, folder, path, boveda, carpeta, ruta",
        ),
        entry(
            Page::General,
            Msg::SettingsVault,
            Msg::SettingsFile,
            "settings:nav:general",
            "settings file, toml, archivo de ajustes",
        ),
        entry(
            Page::Editor,
            Msg::SettingsNoteText,
            Msg::FontSize,
            "settings:slider:font-size",
            "size, text, tamano, texto",
        ),
        entry(
            Page::Editor,
            Msg::SettingsNoteText,
            Msg::LineHeight,
            "settings:slider:line-height",
            "spacing, leading, interlineado, espacio",
        ),
        entry(
            Page::Editor,
            Msg::SettingsPageLayout,
            Msg::ReadableLineLength,
            "settings:toggle:readable-line-length",
            "width, measure, ancho, lectura",
        ),
        entry(
            Page::Editor,
            Msg::SettingsPageLayout,
            Msg::LineWidth,
            "settings:toggle:readable-line-length",
            "width, measure, ancho",
        ),
        entry(
            Page::Files,
            Msg::SettingsFolders,
            Msg::NewNoteLocation,
            "settings:dropdown:new-note-location",
            "note, location, nota, ubicacion",
        ),
        entry(
            Page::Files,
            Msg::SettingsFolders,
            Msg::NewNoteFolder,
            "settings:dropdown:new-note-location",
            "folder, carpeta",
        ),
        entry(
            Page::Files,
            Msg::SettingsFolders,
            Msg::AttachmentFolder,
            "settings:text:attachment-folder",
            "attachment, image, adjunto, imagen",
        ),
        entry(
            Page::Files,
            Msg::SettingsLinks,
            Msg::LinkFormat,
            "settings:dropdown:link-format",
            "link, wikilink, markdown, enlace",
        ),
        themes(
            Page::Appearance,
            Msg::BuiltInThemes,
            Msg::ThemeObsidianDark,
            "settings:preset:obsidian-dark",
            "theme, palette, dark, tema, paleta, oscuro",
        ),
        themes(
            Page::Appearance,
            Msg::BuiltInThemes,
            Msg::ThemeObsidianLight,
            "settings:preset:obsidian-light",
            "theme, palette, light, tema, paleta, claro",
        ),
        themes(
            Page::Appearance,
            Msg::BuiltInThemes,
            Msg::ColorScheme,
            "settings:themes",
            "dark, light, system, mode, oscuro, claro, sistema, modo",
        ),
        themes(
            Page::Appearance,
            Msg::CustomThemes,
            Msg::CreateTheme,
            "settings:theme:create",
            "theme, palette, custom, tema, paleta, personalizado",
        ),
        // The Markdown colors live in a custom theme's studio; the row leads to creating one.
        Hit {
            id: "theme:markdown-colors".to_owned(),
            ..themes(
                Page::Appearance,
                Msg::CustomThemes,
                Msg::MarkdownColors,
                "settings:theme:create",
                "markdown, heading, title, bold, italic, underline, highlight, tag, code, quote, \
                 encabezado, titulo, negrita, cursiva, subrayado, resaltado, etiqueta, codigo, cita",
            )
        },
        // Motion sits under both Appearance tabs; the jump opens the gallery, never the studio.
        themes(
            Page::Appearance,
            Msg::SettingsMotion,
            Msg::SettingsMotion,
            motion_focus,
            "motion, animation, reduced, movimiento, animacion",
        ),
        typography(
            Page::Appearance,
            Msg::TypographyFonts,
            Msg::InterfaceFont,
            "settings:font:ui_font",
            "font, typeface, interface, fuente, tipografia, interfaz",
        ),
        typography(
            Page::Appearance,
            Msg::TypographyFonts,
            Msg::NoteFont,
            "settings:font:text_font",
            "font, typeface, note, fuente, tipografia, nota",
        ),
        typography(
            Page::Appearance,
            Msg::TypographyFonts,
            Msg::CodeFont,
            "settings:font:code_font",
            "font, mono, code, fuente, tipografia, codigo",
        ),
        typography(
            Page::Appearance,
            Msg::TypographySizes,
            Msg::InterfaceFontSize,
            "settings:slider:ui-font-size",
            "size, font, tamano, fuente",
        ),
        typography(
            Page::Appearance,
            Msg::TypographySizes,
            Msg::CodeFontSize,
            "settings:slider:code-font-size",
            "size, font, code, tamano, fuente, codigo",
        ),
        entry(
            Page::Study,
            Msg::StudyTargets,
            Msg::StudyDailyNewCards,
            "settings:slider:new-cards-per-day",
            "study, cards, tarjetas, estudio",
        ),
        entry(
            Page::Study,
            Msg::StudyTargets,
            Msg::StudyTargetRetention,
            "settings:slider:desired-retention",
            "retention, repaso, retencion",
        ),
        entry(
            Page::Study,
            Msg::StudyTargets,
            Msg::StudyExamRetention,
            "settings:slider:exam-retention",
            "exam, retention, examen, retencion",
        ),
        entry(
            Page::Ai,
            Msg::AiSettingsAssistant,
            Msg::AiSettingsEnable,
            "settings:toggle:ai-enabled",
            "ai, ia, assistant, asistente, chatgpt, openai",
        ),
        entry(
            Page::Ai,
            Msg::AiSettingsAccount,
            Msg::AiSettingsSignIn,
            "settings:nav:ai",
            "ai, ia, chatgpt, account, cuenta, sign in, login, iniciar sesion",
        ),
        entry(
            Page::Ai,
            Msg::AiSettingsAccount,
            Msg::AiSettingsModel,
            "settings:dropdown:ai-model",
            "ai, ia, model, modelo, gpt",
        ),
    ];
    hits.extend(ai_entries(state));
    hits.extend(vim_entries());
    hits.push(entry(
        Page::Hotkeys,
        Msg::HotkeyPresetLabel,
        Msg::HotkeyPresetLabel,
        "settings:hotkeys-preset:obsidian",
        "preset, obsidian, vscode, atajos, preajuste",
    ));
    for (id, name) in pages::hotkey_commands(state) {
        let label = name
            .split_once(": ")
            .map_or(name.as_str(), |(_, label)| label)
            .to_owned();
        let group = match id.split_once(':').map(|(prefix, _)| prefix) {
            Some("switcher" | "command-palette" | "global-search" | "graph") => {
                Msg::HotkeyNavigation
            }
            Some("file-explorer" | "daily-notes" | "markdown" | "editor") => Msg::HotkeyNotes,
            Some("workspace" | "app" | "sync") => Msg::HotkeyWorkspace,
            _ => Msg::HotkeyOther,
        };
        let focus = if state.settings.config.hotkeys.bindings_for(&id).is_empty() {
            "settings:nav:hotkeys".to_owned()
        } else {
            format!("settings:hotkey:{id}:key:0")
        };
        hits.push(Hit {
            page: Page::Hotkeys,
            group,
            label,
            id: focus.trim_start_matches("settings:").to_owned(),
            focus,
            keywords: "hotkey, shortcut, keys, atajo, tecla",
            studio: None,
        });
    }
    // Two rows can share a control (the vault folder and its settings file): suffix the second.
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for hit in &mut hits {
        let count = seen.entry(hit.id.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            hit.id = format!("{}-{count}", hit.id);
        }
    }
    hits
}

/// Settings → Vim's rows. Every row shares the Vim words in both languages, so `vim`, `modal`
/// or `atajos` lists the whole page.
fn vim_entries() -> Vec<Hit> {
    const VIM: &str = "vim, modal, motions, keymap, escape, normal, visual, insert, reading, navigation, atajos, lectura, navegacion, movimientos, insertar";
    vec![
        entry(
            Page::Vim,
            Msg::VimSectionMode,
            Msg::VimEnable,
            "settings:toggle:vim-enabled",
            VIM,
        ),
        entry(
            Page::Vim,
            Msg::VimContexts,
            Msg::VimEditorMotions,
            "settings:toggle:vim-editor-motions",
            "vim, editor, modal, motions, normal, insert, visual, movimientos, editar",
        ),
        entry(
            Page::Vim,
            Msg::VimContexts,
            Msg::VimReadingMotions,
            "settings:toggle:vim-reading-motions",
            "vim, reading, scroll, motions, lectura, desplazar, movimientos",
        ),
        entry(
            Page::Vim,
            Msg::VimContexts,
            Msg::VimNavigationMotions,
            "settings:toggle:vim-navigation-motions",
            "vim, navigation, explorer, files, navegacion, explorador, archivos",
        ),
        entry(
            Page::Vim,
            Msg::VimBehavior,
            Msg::VimStartInsert,
            "settings:toggle:vim-start-insert",
            "vim, insert, start, insertar, empezar",
        ),
        entry(
            Page::Vim,
            Msg::VimBehavior,
            Msg::VimSystemClipboard,
            "settings:toggle:vim-system-clipboard",
            "vim, clipboard, yank, paste, portapapeles, copiar, pegar",
        ),
        entry(
            Page::Vim,
            Msg::VimBehavior,
            Msg::VimShowIndicator,
            "settings:toggle:vim-show-indicator",
            "vim, mode, status bar, indicator, modo, barra de estado, indicador",
        ),
        entry(
            Page::Vim,
            Msg::VimBehavior,
            Msg::VimEscapeSequence,
            "settings:text:vim-escape-sequence",
            "vim, escape, jk, jj, insert, salida, escapar, insertar",
        ),
        entry(
            Page::Vim,
            Msg::VimBehavior,
            Msg::VimEscapeTimeout,
            "settings:slider:vim-escape-timeout",
            "vim, timeout, escape, sequence, espera, tiempo, secuencia",
        ),
        entry(
            Page::Vim,
            Msg::VimBehavior,
            Msg::VimScrollStep,
            "settings:slider:vim-scroll-step",
            "vim, scroll, reading, lines, desplazamiento, lectura, lineas",
        ),
        entry(
            Page::Vim,
            Msg::VimBehavior,
            Msg::VimHalfPage,
            "settings:slider:vim-half-page",
            "vim, scroll, half page, ctrl+d, media pagina, desplazamiento",
        ),
        entry(
            Page::Vim,
            Msg::VimKeymaps,
            Msg::VimKeymaps,
            "settings:text:vim-keymap-keys",
            VIM,
        ),
    ]
}

/// The hits whose label, group, page or keywords contain the query.
pub(super) fn matches(state: &State, query: &str) -> Vec<Hit> {
    let needle = fold(query);
    if needle.is_empty() {
        return Vec::new();
    }
    index(state)
        .into_iter()
        .filter(|hit| {
            fold(&hit.label).contains(&needle)
                || fold(t(hit.group)).contains(&needle)
                || fold(hit.page.title()).contains(&needle)
                || fold(i18n::in_language(Lang::Es, hit.group)).contains(&needle)
                || hit
                    .keywords
                    .split(',')
                    .any(|keyword| fold(keyword.trim()).contains(&needle))
        })
        .collect()
}

/// Lowercase and without accents, so `tipografia` finds `Tipografía`.
fn fold(value: &str) -> String {
    value
        .chars()
        .flat_map(|character| {
            let plain = match character {
                'á' | 'à' | 'ä' | 'â' | 'ã' | 'Á' | 'À' | 'Ä' | 'Â' | 'Ã' => 'a',
                'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
                'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
                'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' => 'o',
                'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
                'ñ' | 'Ñ' => 'n',
                'ç' | 'Ç' => 'c',
                other => other,
            };
            plain.to_lowercase()
        })
        .collect()
}

/// The content header while a search runs: what is being searched and how much matched.
pub(super) fn header(theme: &Theme, state: &State, count: usize) -> El {
    let query = state.settings.search.text.trim().to_owned();
    let summary = if count == 1 {
        i18n::fill(Msg::SearchResultOne, &count.to_string())
    } else {
        i18n::fill(Msg::SearchResultMany, &count.to_string())
    };
    let summary = if count == 0 {
        i18n::fill(Msg::SearchNoMatches, &query)
    } else {
        summary
    };
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(
            text(t(Msg::SearchSettings))
                .key("settings:search-title")
                .font(theme.ui_at(22.0, 600.0).lh(28.0))
                .color(theme.text_normal)
                .w_full()
                .truncate(),
        )
        .child(
            text(summary)
                .font(theme.ui_at(12.5, 400.0).lh(17.0))
                .color(theme.text_muted)
                .w_full()
                .truncate(),
        )
}

/// The results: one row per setting, grouped under its page.
pub(super) fn view(theme: &Theme, hits: &[Hit]) -> El {
    let mut list = col().key("settings:search-results").w_full().min_w(0.0);
    let mut current: Option<Page> = None;
    for hit in hits {
        if current != Some(hit.page) {
            if current.is_some() {
                list = list.child(el().h(18.0));
            }
            current = Some(hit.page);
            list = list.child(
                text(hit.page.title().to_owned())
                    .font(theme.ui_at(12.0, 600.0).lh(16.0))
                    .color(theme.text_muted)
                    .w_full()
                    .pb(2.0),
            );
        }
        list = list.child(result_row(theme, hit));
    }
    list
}

fn result_row(theme: &Theme, hit: &Hit) -> El {
    let key = format!("settings:search:{}", hit.id);
    let opened = hit.clone();
    let meta = format!(
        "{} · {}",
        hit.page.title(),
        i18n::in_language(crate::i18n::active(), hit.group)
    );
    row()
        .key(key)
        .role("button")
        .label(format!("{} — {meta}", hit.label))
        .focusable(true)
        .press_on_return()
        .min_h(38.0)
        .mx(-8.0)
        .px(8.0)
        .py(6.0)
        .gap(12.0)
        .items_center()
        .radius(6.0)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.995)
        .focus_border(theme.text_faint)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| open(state, tx, &opened))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .items_start()
                .child(
                    text(hit.label.clone())
                        .font(theme.ui(500.0))
                        .color(theme.text_normal)
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(meta)
                        .font(theme.ui_at(11.5, 400.0).lh(15.0))
                        .color(theme.text_muted)
                        .w_full()
                        .truncate(),
                ),
        )
        .child(icon(&icons::CHEVRON_RIGHT, 12.0).color(theme.text_faint))
}

/// Opens the page a result belongs to and focuses its control.
fn open(state: &mut State, tx: &mut Tx, hit: &Hit) {
    if let Some(section) = hit.studio {
        state.settings.studio.section = section;
    }
    state.select_page(hit.page, tx);
    // The target is painted by the next commit, after the page switch: focus waits for it.
    state.settings.set_pending_focus(hit.focus.clone());
}
