//! The message catalog: English and Spanish text for the shell.
//!
//! Every user-visible string is a [`Msg`]. A key without a Spanish entry falls back to English,
//! so a missing translation never shows a key or an empty label. Templates hold at most one `{}`,
//! filled by [`fill`]. Log lines and internal ids are not part of the catalog.
//!
//! The active language is per thread, set once per frame by [`set`] from the vault settings. The
//! UI runs on one thread, and tests that render in Spanish do not affect other tests.

use std::cell::Cell;

use core_config::Language;

/// A language the catalog has text for. [`Language::Auto`] resolves to one of these.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    En,
    Es,
}

thread_local! {
    static ACTIVE: Cell<Lang> = const { Cell::new(Lang::En) };
}

/// Makes `language` the active one for this thread. `Auto` follows the system locale.
pub fn set(language: Language) {
    ACTIVE.set(match language {
        Language::Auto => system_language(),
        Language::En => Lang::En,
        Language::Es => Lang::Es,
    });
}

/// The active language.
pub fn active() -> Lang {
    ACTIVE.get()
}

/// The language of the system locale, English when it has no catalog. Tests always get English
/// so they do not depend on the machine they run on.
fn system_language() -> Lang {
    if cfg!(test) {
        return Lang::En;
    }
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty());
    match locale {
        Some(locale) if locale.starts_with("es") => Lang::Es,
        _ => Lang::En,
    }
}

/// The text of `key` in the active language.
pub fn t(key: Msg) -> &'static str {
    in_language(active(), key)
}

/// The text of `key` in `lang`, English when that language has no entry.
pub fn in_language(lang: Lang, key: Msg) -> &'static str {
    match lang {
        Lang::En => key.en(),
        Lang::Es => key.es().unwrap_or_else(|| key.en()),
    }
}

/// The text of `key` with its `{}` replaced by `value`.
pub fn fill(key: Msg, value: &str) -> String {
    t(key).replacen("{}", value, 1)
}

/// The palette name of a command: the catalog text for its id, or `english` when the command
/// has no entry yet (a new feature that has not been translated).
pub fn command_name(id: &str, english: &'static str) -> &'static str {
    use core_config::commands as ids;
    let key = match id {
        "app:focus-explorer" => Msg::FocusExplorer,
        "app:toggle-left-sidebar" => Msg::ToggleLeftSidebar,
        "app:toggle-status-bar" => Msg::ToggleStatusBar,
        ids::TOGGLE_RIGHT_SIDEBAR => Msg::ToggleRightSidebar,
        ids::QUICK_SWITCHER => Msg::OpenQuickSwitcher,
        ids::COMMAND_PALETTE => Msg::OpenCommandPalette,
        ids::NEW_NOTE => Msg::CreateNewNote,
        ids::NEW_FOLDER => Msg::CreateNewFolder,
        ids::RENAME => Msg::RenameFile,
        ids::DELETE => Msg::DeleteFile,
        ids::OPEN_DAILY_NOTE => Msg::OpenDailyNote,
        ids::SETTINGS => Msg::OpenSettings,
        ids::TOGGLE_READING_VIEW => Msg::ToggleReadingView,
        "editor:fold" => Msg::FoldSection,
        "editor:unfold" => Msg::UnfoldSection,
        "editor:fold-all" => Msg::FoldAllSections,
        "editor:unfold-all" => Msg::UnfoldAllSections,
        ids::NEW_TAB => Msg::NewTab,
        ids::CLOSE_TAB => Msg::CloseCurrentTab,
        ids::NEXT_TAB => Msg::NextTab,
        ids::PREVIOUS_TAB => Msg::PreviousTab,
        ids::BACK => Msg::NavigateBack,
        ids::FORWARD => Msg::NavigateForward,
        ids::SPLIT_RIGHT => Msg::SplitRight,
        ids::OPEN_GRAPH => Msg::OpenGraphView,
        "app:toggle-zen-mode" => Msg::ToggleZenMode,
        "app:help" => Msg::Help,
        "bookmarks:toggle" => Msg::ToggleBookmarks,
        "bookmarks:toggle-note" => Msg::ToggleNoteBookmark,
        "bookmarks:add-search" => Msg::PinCurrentSearch,
        "bookmarks:open" => Msg::OpenBookmarks,
        "templates:insert" => Msg::InsertTemplate,
        "trash:open" => Msg::OpenTrash,
        ids::SYNC => Msg::OpenSyncPanel,
        "sync:history" => Msg::SyncHistoryCommand,
        "study:flashcards-panel" => Msg::OpenFlashcardsPanel,
        "markdown:source-mode" => Msg::ToggleSourceMode,
        "graph:local" => Msg::OpenLocalGraph,
        "vault:switch" => Msg::SwitchVault,
        "study:note" => Msg::StudyCommandNote,
        "study:quick" => Msg::StudyCommandQuick,
        "study:vault" => Msg::StudyCommandVault,
        "study:planner" => Msg::StudyCommandPlanner,
        "study:due" => Msg::StudyCommandDue,
        "study:retry" => Msg::StudyCommandRetry,
        "study:discard" => Msg::StudyCommandDiscard,
        ids::OPEN_AI => Msg::AiOpenCommand,
        ids::AI_SUGGEST_FLASHCARDS => Msg::AiSuggestCommand,
        ids::AI_FOLDER_FLASHCARDS => Msg::AiFolderCardsCommand,
        "ai:sign-in" => Msg::AiSignInCommand,
        "ai:sign-out" => Msg::AiSignOutCommand,
        ids::AI_INLINE => Msg::CommandAiInline,
        ids::AI_NEW_CHAT => Msg::CommandAiNewChat,
        ids::AI_TOGGLE_MODE => Msg::CommandAiToggleMode,
        "ai:explain-card" => Msg::CommandAiExplainCard,
        "ai:weak-topics" => Msg::CommandAiWeakTopics,
        ids::FIND => Msg::FindCommand,
        ids::REPLACE => Msg::ReplaceCommand,
        ids::ZOOM_IN => Msg::ZoomIn,
        ids::ZOOM_OUT => Msg::ZoomOut,
        ids::RESET_ZOOM => Msg::ResetZoom,
        ids::TOGGLE_VIM => Msg::ToggleVim,
        _ => return english,
    };
    t(key)
}

/// The thousands separator of the active language.
pub fn group_separator() -> char {
    match active() {
        Lang::En => ',',
        Lang::Es => '.',
    }
}

macro_rules! catalog {
    ($($variant:ident => $en:literal $(, $es:literal)?;)*) => {
        /// One user-visible string.
        ///
        /// A key enters the catalog with the text for both languages, and the view that shows it
        /// may land in a later change, so an entry waiting for its view is not dead code: the
        /// catalog tests check that it has text and keeps its placeholder.
        #[allow(dead_code)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Msg {
            $($variant),*
        }

        impl Msg {
            /// Every key, for the catalog test.
            #[cfg(test)]
            const ALL: &'static [Msg] = &[$(Msg::$variant),*];

            fn en(self) -> &'static str {
                match self {
                    $(Msg::$variant => $en),*
                }
            }

            fn es(self) -> Option<&'static str> {
                match self {
                    $(Msg::$variant => None::<&'static str> $(.or(Some($es)))?),*
                }
            }
        }
    };
}

catalog! {
    // Ribbon and sidebar
    Ribbon => "Ribbon", "Barra lateral de acciones";
    CollapseSidebar => "Collapse sidebar", "Contraer barra lateral";
    ExpandSidebar => "Expand sidebar", "Expandir barra lateral";
    NewNote => "New note", "Nueva nota";
    Search => "Search", "Buscar";
    GraphView => "Graph view", "Vista de grafo";
    OpenGraphView => "Open graph view", "Abrir vista de grafo";
    Canvas => "Canvas", "Lienzo";
    DailyNotes => "Daily notes", "Notas diarias";
    GitHubSync => "GitHub sync", "Sincronización con GitHub";
    CommandPalette => "Command palette", "Paleta de comandos";
    ToggleLeftSidebar => "Toggle left sidebar", "Mostrar u ocultar la barra lateral";
    Files => "Files", "Archivos";
    Bookmarks => "Bookmarks", "Marcadores";
    NewFolder => "New folder", "Nueva carpeta";
    SortFiles => "Sort files", "Ordenar archivos";
    CollapseAll => "Collapse all", "Contraer todo";
    VaultFiles => "Vault files", "Archivos de la bóveda";
    SwitchVault => "Switch vault", "Cambiar de bóveda";
    Help => "Help", "Ayuda";
    Settings => "Settings", "Ajustes";

    // Workspace, tabs and panes
    OpenNotes => "Open notes", "Notas abiertas";
    OpenTabs => "Open tabs", "Pestañas abiertas";
    NewTab => "New tab", "Nueva pestaña";
    AllTabs => "All tabs", "Todas las pestañas";
    CloseTabNamed => "Close {}", "Cerrar {}";
    CloseTab => "Close tab", "Cerrar pestaña";
    UnsavedChanges => "Unsaved changes", "Cambios sin guardar";
    Back => "Back", "Atrás";
    Forward => "Forward", "Adelante";
    ReadingView => "Reading view", "Vista de lectura";
    MoreOptions => "More options", "Más opciones";
    PaneOptions => "Pane options", "Opciones del panel";
    SplitRight => "Split right", "Dividir a la derecha";
    LoadingVault => "Loading vault...", "Cargando la bóveda...";
    CreateNewNoteShortcut => "Create new note (Ctrl N)", "Crear nota nueva (Ctrl N)";
    GoToFileShortcut => "Go to file (Ctrl O)", "Ir al archivo (Ctrl O)";
    Close => "Close", "Cerrar";
    DismissNotice => "Dismiss notice", "Descartar el aviso";

    // Status bar
    DocumentStatistics => "Document statistics", "Estadísticas del documento";
    BacklinkOne => "{} backlink", "{} enlace entrante";
    BacklinkMany => "{} backlinks", "{} enlaces entrantes";
    PropertyOne => "{} property", "{} propiedad";
    PropertyMany => "{} properties", "{} propiedades";
    WordOne => "{} word", "{} palabra";
    WordMany => "{} words", "{} palabras";
    CharacterOne => "{} character", "{} carácter";
    CharacterMany => "{} characters", "{} caracteres";
    ShowBacklinks => "Show backlinks", "Mostrar enlaces entrantes";

    // Palette and commands
    QuickSwitcher => "Quick switcher", "Cambio rápido";
    SwitcherPlaceholder => "Find a note...", "Buscar una nota...";
    CommandsPlaceholder => "Select a command...", "Elige un comando...";
    SwitcherFooter => "↑↓ to navigate   ↵ to open   esc to dismiss",
        "↑↓ para moverte   ↵ para abrir   esc para cerrar";
    CommandsFooter => "↑↓ to navigate   ↵ to run   esc to dismiss",
        "↑↓ para moverte   ↵ para ejecutar   esc para cerrar";
    NoNotesFound => "No notes found.", "No se encontraron notas.";
    NoCommandsFound => "No commands found.", "No se encontraron comandos.";
    OpenQuickSwitcher => "Open quick switcher", "Abrir el cambio rápido";
    OpenCommandPalette => "Open command palette", "Abrir la paleta de comandos";
    FocusExplorer => "Focus file explorer", "Enfocar el explorador de archivos";
    CreateNewNote => "Create new note", "Crear nota nueva";
    OpenSettings => "Open settings", "Abrir ajustes";
    CloseCurrentTab => "Close current tab", "Cerrar la pestaña actual";
    NextTab => "Next tab", "Pestaña siguiente";
    PreviousTab => "Previous tab", "Pestaña anterior";
    NavigateBack => "Navigate back", "Ir atrás";
    NavigateForward => "Navigate forward", "Ir adelante";

    // Note operations
    NotesWorkerFailed => "Could not start the notes worker", "No se pudo iniciar el trabajador de notas";
    WatcherNotStarted => "The vault watcher could not start, so external edits are not noticed",
        "No se pudo iniciar el observador de la bóveda, así que no se detectarán ediciones externas";
    WatcherStopped => "The vault watcher stopped", "El observador de la bóveda se detuvo";
    VaultNotReread => "The vault could not be re-read, so the explorer may be stale",
        "No se pudo volver a leer la bóveda, así que el explorador puede estar desactualizado";
    VaultStillLoading => "The vault is still loading; try again in a moment.",
        "La bóveda aún se está cargando; inténtalo de nuevo en un momento.";
    MovedToTrash => "Moved {} to the vault's trash.", "{} se movió a la papelera de la bóveda.";
    CreatedNote => "Created {}.", "Se creó {}.";
    SelectToRename => "Select a note or folder to rename.", "Selecciona una nota o carpeta para renombrar.";
    SelectToDelete => "Select a note or folder to delete.", "Selecciona una nota o carpeta para eliminar.";
    NameEmpty => "A name cannot be empty.", "El nombre no puede estar vacío.";
    NameHasSlash => "A name cannot contain a slash. Move the note instead.",
        "El nombre no puede contener una barra. Mueve la nota en su lugar.";
    RenameFolder => "Rename folder", "Renombrar carpeta";
    RenameNote => "Rename note", "Renombrar nota";
    DeleteFolder => "Delete folder", "Eliminar carpeta";
    DeleteNote => "Delete note", "Eliminar nota";
    NewName => "New name", "Nombre nuevo";
    Cancel => "Cancel", "Cancelar";
    Rename => "Rename", "Renombrar";
    Delete => "Delete", "Eliminar";
    MoveToTrash => "Move to trash", "Mover a la papelera";
    TrashFolderPrompt => "Move {} and everything inside it to the vault's trash?",
        "¿Mover {} y todo su contenido a la papelera de la bóveda?";
    TrashNotePrompt => "Move {} to the vault's trash?", "¿Mover {} a la papelera de la bóveda?";
    FileActions => "File actions", "Acciones de archivo";
    NewNoteHere => "New note here", "Nueva nota aquí";
    NewFolderHere => "New folder here", "Nueva carpeta aquí";
    OpenDailyNote => "Open today's daily note", "Abrir la nota diaria de hoy";
    MovedEntries => "Moved {} entries", "Se movieron {} elementos";
    RenamedTo => "Renamed to {}", "Renombrado a {}";
    LinksRewritten => "{} links rewritten", "{} enlaces reescritos";
    LinksLeftChanged => "{} notes changed on disk and kept their links",
        "{} notas cambiaron en el disco y conservaron sus enlaces";
    NotesNotUpdated => "{} notes could not be updated", "{} notas no se pudieron actualizar";
    ChangedOnDiskKept => "{} changed on disk. This tab keeps its local edits; the file was not overwritten.",
        "{} cambió en el disco. Esta pestaña conserva sus ediciones locales; el archivo no se sobrescribió.";
    DeletedOnDiskKept => "{} was deleted on disk. This tab keeps its contents.",
        "{} se eliminó en el disco. Esta pestaña conserva su contenido.";
    HotkeyNewFolder => "File explorer: Create new folder", "Explorador de archivos: Crear carpeta nueva";
    HotkeyRename => "File explorer: Rename file", "Explorador de archivos: Renombrar archivo";
    HotkeyDelete => "File explorer: Delete file", "Explorador de archivos: Eliminar archivo";
    HotkeyDailyNote => "Daily notes: Open today's daily note", "Notas diarias: Abrir la nota diaria de hoy";
    CreateNewFolder => "Create new folder", "Crear carpeta nueva";
    RenameFile => "Rename file", "Renombrar archivo";
    DeleteFile => "Delete file", "Eliminar archivo";

    LegacyTrashKept => "Older trash entries were left in place and are never deleted automatically.",
        "Las entradas antiguas de la papelera se dejaron en su sitio y no se borran automáticamente.";
    SaveConflict => "{} changed on disk. Margen kept your version and did not overwrite it.",
        "{} cambió en el disco. Margen conservó tu versión y no la sobrescribió.";
    CouldNotSave => "Could not save {}", "No se pudo guardar {}";
    BufferKept => "your text is kept in the open tab",
        "tu texto sigue en la pestaña abierta";
    UnsavedChangesKept => "{} has unsaved changes and stays open.",
        "{} tiene cambios sin guardar y sigue abierto.";
    DraftNotKept => "Could not save {} or keep a recovery copy. The window stays open so your text is not lost.",
        "No se pudo guardar {} ni guardar una copia de recuperación. La ventana sigue abierta para no perder tu texto.";
    VaultKeptForDraft => "Could not save {} or keep a recovery copy, so the vault was not reloaded.",
        "No se pudo guardar {} ni guardar una copia de recuperación, así que la bóveda no se recargó.";

    SearchMatchGone => "The match is no longer in {}.",
        "La coincidencia ya no está en {}.";

    // Reading view
    Properties => "Properties", "Propiedades";
    AddProperty => "+ Add property", "+ Añadir propiedad";
    AddItem => "+ Add item", "+ Añadir elemento";
    PropertyName => "Property name", "Nombre de la propiedad";
    PropertyNamePlaceholder => "Name", "Nombre";
    PropertyValue => "Property value", "Valor de la propiedad";
    PropertyType => "Property type", "Tipo de propiedad";
    PropertyTypeNamed => "Property type: {}", "Tipo de propiedad: {}";
    RemoveProperty => "Remove property", "Quitar la propiedad";
    RemovePropertyNamed => "Remove property {}", "Quitar la propiedad {}";
    ListItem => "List item", "Elemento de la lista";
    ListItemPlaceholder => "Item", "Elemento";
    RemoveItem => "Remove item", "Quitar el elemento";
    PropertyExists => "A property named \"{}\" already exists", "Ya existe una propiedad llamada «{}»";
    PropertyNeedsName => "A property needs a name", "Una propiedad necesita un nombre";
    Empty => "Empty", "Vacío";
    Task => "Task", "Tarea";
    CouldNotOpenTarget => "Could not open {}", "No se pudo abrir {}";

    // Settings modal
    SettingsTitle => "Settings", "Ajustes";
    SettingsSections => "Settings sections", "Secciones de ajustes";
    SettingsGroupOptions => "Options", "Opciones";
    SettingsGroupFeatures => "Core features", "Funciones";
    CloseSettings => "Close settings", "Cerrar ajustes";
    SearchSettings => "Search settings", "Buscar en ajustes";
    ClearSearch => "Clear search", "Borrar búsqueda";
    SearchResultOne => "{} setting", "{} ajuste";
    SearchResultMany => "{} settings", "{} ajustes";
    SearchNoMatches => "No settings match \"{}\"", "Ningún ajuste coincide con «{}»";
    PageGeneral => "General", "General";
    PageEditor => "Editor", "Editor";
    PageFiles => "Files and links", "Archivos y enlaces";
    PageAppearance => "Appearance", "Apariencia";
    PageHotkeys => "Hotkeys", "Atajos";
    SettingsGeneralSummary => "Language and how new tabs open.", "Idioma y cómo se abren las pestañas nuevas.";
    SettingsEditorSummary => "How note text looks while you write.", "Cómo se ve el texto de las notas mientras escribes.";
    SettingsFilesSummary => "Where new files go and how links are written.", "Dónde van los archivos nuevos y cómo se escriben los enlaces.";
    SettingsAppearanceSummary => "Palette and typefaces.", "Paleta y tipografías.";
    SettingsHotkeysSummary => "Every command and its keys.", "Cada comando y sus teclas.";
    SettingsStudySummary => "Daily cards and retention targets.",
        "Tarjetas diarias y objetivos de retención.";
    SettingsDefaults => "Defaults", "Preferencias";
    SettingsVault => "Vault", "Bóveda";
    SettingsNoteText => "Note text", "Texto de las notas";
    SettingsPageLayout => "Page layout", "Diseño de página";
    SettingsFolders => "Folders", "Carpetas";
    SettingsLinks => "Links", "Enlaces";
    SettingsWriterStopped => "The settings writer stopped; changes stay in memory.",
        "El escritor de ajustes se detuvo; los cambios quedan en memoria.";
    SettingsSaveFailed => "Could not save the settings: {}", "No se pudieron guardar los ajustes: {}";

    // Settings rows
    DefaultView => "Default view", "Vista predeterminada";
    DefaultViewRow => "Default view for new tabs", "Vista de pestañas nuevas";
    DefaultViewHelp => "How a new tab opens.", "Cómo se abre una pestaña nueva.";
    VaultFolder => "Vault folder", "Carpeta de la bóveda";
    VaultFolderHelp => "Where this vault's notes live.",
        "Dónde viven las notas de esta bóveda.";
    SettingsFile => "Settings file", "Archivo de ajustes";
    SettingsFileHelp => "Saved with the notes, not with the app.",
        "Se guarda con las notas, no con la aplicación.";
    Language => "Language", "Idioma";
    LanguageHelp => "The language of menus and labels.", "El idioma de los menús y las etiquetas.";
    LanguageAuto => "Automatic", "Automático";
    LanguageEnglish => "English", "English";
    LanguageSpanish => "Español", "Español";
    FontSize => "Font size", "Tamaño de fuente";
    FontSizeHelp => "Size of note text.", "Tamaño del texto de las notas.";
    LineHeight => "Line height", "Altura de línea";
    LineHeightHelp => "Spacing as a multiple of the text size.",
        "Interlineado como múltiplo del tamaño del texto.";
    ReadableLineLength => "Readable line length", "Longitud de línea legible";
    ReadableLineLengthHelp => "Keep lines at a comfortable width.",
        "Mantén las líneas en un ancho cómodo.";
    LineWidth => "Line width", "Ancho de línea";
    LineWidthHelp => "The widest a line may get.",
        "El ancho máximo de una línea.";
    NewNoteLocation => "Default location for new notes", "Ubicación predeterminada de las notas nuevas";
    NewNoteLocationHelp => "Where a note without a folder goes.",
        "Dónde va una nota sin carpeta.";
    NewNoteFolder => "Folder for new notes", "Carpeta para notas nuevas";
    NewNoteFolderHelp => "Used when the location is a named folder.",
        "Se usa cuando la ubicación es una carpeta.";
    NewNoteFolderExample => "Example: Inbox", "Ejemplo: Bandeja";
    AttachmentFolder => "Default location for new attachments", "Ubicación predeterminada de los adjuntos nuevos";
    AttachmentFolderHelp => "Where pasted images and files are stored.",
        "Dónde se guardan las imágenes y archivos pegados.";
    AttachmentFolderExample => "Example: Assets", "Ejemplo: Recursos";
    LinkFormat => "New link format", "Formato de enlaces nuevos";
    LinkFormatHelp => "How a new link to a note is written.",
        "Cómo se escribe un enlace nuevo a una nota.";
    ColorScheme => "Obsidian mode", "Modo de Obsidian";
    InterfaceFontSize => "Interface font size", "Tamaño de fuente de la interfaz";
    TypographyFonts => "Typefaces", "Tipografías";
    TypographySizes => "Sizes", "Tamaños";
    InterfaceFontHelp => "Menus, tabs and controls.", "Menús, pestañas y controles.";
    NoteFontHelp => "Note text and headings.", "Texto de las notas y encabezados.";
    CodeFontHelp => "Code and monospace text.", "Código y texto monoespaciado.";
    FontResolvedAs => "Resolves to {}.", "Se resuelve como {}.";
    LivePreview => "Live preview", "Vista previa en vivo";
    ThemeObsidianDark => "Obsidian Dark", "Obsidian oscuro";
    ThemeObsidianLight => "Obsidian Light", "Obsidian claro";
    Themes => "Themes", "Temas";
    Typography => "Typography", "Tipografía";
    BuiltInThemes => "Built-in themes", "Temas integrados";
    CustomThemes => "Custom themes", "Temas personalizados";
    CreateTheme => "New theme", "Nuevo tema";
    DuplicateTheme => "Duplicate active", "Duplicar activo";
    ThemeEmpty => "No custom themes in this vault.", "Esta bóveda no tiene temas personalizados.";
    EditPalette => "Edit palette", "Editar paleta";
    ThemeName => "Theme name", "Nombre del tema";
    ThemeNameFormat => "Use up to 64 lowercase letters, numbers, hyphens, or underscores.",
        "Usa hasta 64 letras minúsculas, números, guiones o guiones bajos.";
    ThemeNameTaken => "That name is already in use.", "Ese nombre ya está en uso.";
    ThemeUnavailable => "Theme '{}' is unavailable. Showing the Obsidian palette.",
        "El tema «{}» no está disponible. Se muestra la paleta de Obsidian.";
    ThemeWriteFailed => "Could not update the theme: {}", "No se pudo actualizar el tema: {}";
    ThemeBasedOn => "Based on {}", "Basado en {}";
    ThemeSaving => "Saving…", "Guardando…";
    ThemeUnsaved => "Unsaved", "Sin guardar";
    ThemeSaved => "Saved", "Guardado";
    SaveTheme => "Save theme", "Guardar tema";
    DeleteTheme => "Delete theme", "Eliminar tema";
    ConfirmDeleteTheme => "Move theme to trash", "Mover tema a la papelera";
    Continue => "Continue", "Continuar";
    Done => "Done", "Listo";
    ResetPalette => "Reset palette to base", "Restablecer paleta base";
    ResetToken => "Reset to base", "Restablecer color base";
    PaletteSurfaces => "Surfaces", "Superficies";
    PaletteText => "Text", "Texto";
    PaletteAccents => "Accent and links", "Acento y enlaces";
    PaletteInteractive => "Borders and states", "Bordes y estados";
    PalettePrimary => "Main background", "Fondo principal";
    PaletteSecondary => "Sidebar background", "Fondo de la barra lateral";
    PaletteCode => "Code background", "Fondo del código";
    PaletteTab => "Active tab", "Pestaña activa";
    PaletteNormal => "Body text", "Texto principal";
    PaletteMuted => "Secondary text", "Texto secundario";
    PaletteFaint => "Subtle text", "Texto tenue";
    PaletteAccent => "Accent", "Acento";
    PaletteLink => "Links", "Enlaces";
    PaletteBorder => "Borders", "Bordes";
    PaletteHover => "Hover", "Al pasar el puntero";
    PaletteActive => "Selection", "Selección";
    PaletteInterface => "Interface", "Interfaz";
    PaletteMarkdown => "Markdown", "Markdown";
    MarkdownColors => "Markdown colors", "Colores de Markdown";
    PaletteColorScope => "Colors to edit", "Colores para editar";
    PaletteHeadings => "Title and headings", "Título y encabezados";
    PaletteEmphasis => "Emphasis and inline", "Énfasis y marcas en línea";
    PaletteStructure => "Links, quotes and lists", "Enlaces, citas y listas";
    MdTitle => "Note title", "Título de la nota";
    MdH1 => "Heading 1", "Encabezado 1";
    MdH2 => "Heading 2", "Encabezado 2";
    MdH3 => "Heading 3", "Encabezado 3";
    MdH4 => "Heading 4", "Encabezado 4";
    MdH5 => "Heading 5", "Encabezado 5";
    MdH6 => "Heading 6", "Encabezado 6";
    MdBold => "Bold", "Negrita";
    MdItalic => "Italic", "Cursiva";
    MdUnderline => "Underline", "Subrayado";
    MdStrike => "Strikethrough", "Tachado";
    MdCode => "Inline code", "Código en línea";
    MdHighlight => "Highlight background", "Fondo del resaltado";
    MdTag => "Tags", "Etiquetas";
    MdLinkUnderline => "Link underline", "Subrayado de enlaces";
    MdQuote => "Quote rail", "Barra de cita";
    MdListMarker => "Bullets and numbers", "Viñetas y números";
    FollowsInterface => "Follows the interface colors", "Sigue los colores de la interfaz";
    BelowAa => "Below AA", "No cumple AA";
    ColorPicker => "Color picker", "Selector de color";
    HexColor => "Hexadecimal color", "Color hexadecimal";
    InvalidHexColor => "Enter #rrggbb or #rrggbbaa.", "Escribe #rrggbb o #rrggbbaa.";
    ColorOriginal => "Original", "Original";
    ColorCurrent => "Current", "Actual";
    SuggestedColors => "Suggested colors", "Colores sugeridos";
    SaturationValue => "Color saturation and value", "Saturación y valor del color";
    Hue => "Hue", "Matiz";
    InterfaceFont => "Interface font", "Fuente de la interfaz";
    NoteFont => "Note font", "Fuente de las notas";
    CodeFont => "Code font", "Fuente del código";
    CodeFontSize => "Code font size", "Tamaño de fuente del código";
    SystemDefault => "System default", "Del sistema";
    SameAsInterface => "Same as interface", "Igual que la interfaz";
    SystemMonospace => "System monospace", "Monoespaciada del sistema";
    CustomFont => "Custom", "Personalizada";
    FontListTooLong => "The font list is too long.", "La lista de fuentes es demasiado larga.";
    TypeSpecimen => "Typography preview", "Vista previa de tipografía";
    SpecimenTitle => "A week in notes", "Una semana en notas";
    SpecimenProse => "Start with one idea. Keep related notes nearby in", "Empieza por una idea. Reúne las notas relacionadas en";
    SpecimenLink => "[[Weekly index]]", "[[Índice semanal]]";

    // Settings options
    ViewSource => "Source mode", "Código fuente";
    ViewLive => "Live preview", "Vista en vivo";
    LocationRoot => "Vault folder", "Carpeta de la bóveda";
    LocationCurrent => "Same folder as current file", "La misma carpeta que el archivo actual";
    LocationFolder => "In the folder specified below", "En la carpeta indicada abajo";
    LinkWikilink => "Wikilink", "Wikienlace";
    LinkMarkdown => "Markdown link", "Enlace Markdown";
    SchemeDark => "Dark", "Oscuro";
    SchemeLight => "Light", "Claro";
    SchemeSystem => "System", "Sistema";

    // Hotkeys page
    SearchHotkeys => "Filter commands", "Filtrar comandos";
    NoHotkeysFound => "No matching hotkeys.", "No se encontraron atajos.";
    HotkeyNavigation => "Navigation and search", "Navegación y búsqueda";
    HotkeyNotes => "Notes and editor", "Notas y editor";
    HotkeyWorkspace => "Workspace", "Espacio de trabajo";
    HotkeyOther => "Other commands", "Otros comandos";
    ConflictingHotkey => "{} conflicting hotkey", "{} atajo en conflicto";
    ConflictingHotkeys => "{} conflicting hotkeys", "{} atajos en conflicto";
    NotBound => "Not bound", "Sin asignar";
    RebindHotkey => "Change", "Cambiar";
    ClearHotkey => "Remove shortcut", "Quitar atajo";
    RestoreHotkey => "Restore default", "Restaurar predeterminado";
    RestoreAllHotkeys => "Restore all defaults", "Restaurar todos";
    HotkeyRecording => "Press a shortcut · Esc cancels",
        "Pulsa un atajo · Esc cancela";
    HotkeyRecordCap => "Press keys", "Pulsa teclas";
    HotkeyCapturing => "Recording a shortcut for {}", "Grabando un atajo para {}";
    HotkeyCleared => "Shortcut removed.", "Atajo quitado.";
    HotkeySettings => "Settings: Open settings", "Ajustes: Abrir ajustes";
    HotkeySwitcher => "Quick switcher: Open quick switcher", "Cambio rápido: Abrir el cambio rápido";
    HotkeyPalette => "Command palette: Open command palette",
        "Paleta de comandos: Abrir la paleta de comandos";
    HotkeyNewNote => "File explorer: Create new note", "Explorador de archivos: Crear nota nueva";
    HotkeySearch => "Search: Search in all files", "Buscar: Buscar en todos los archivos";
    ToggleReadingView => "Toggle reading view", "Alternar la vista de lectura";
    FoldSection => "Fold section", "Contraer la sección";
    UnfoldSection => "Unfold section", "Expandir la sección";
    FoldAllSections => "Fold all sections", "Contraer todas las secciones";
    UnfoldAllSections => "Unfold all sections", "Expandir todas las secciones";
    ToggleStatusBar => "Toggle status bar", "Mostrar u ocultar la barra de estado";

    // Right sidebar
    ToggleRightSidebar => "Toggle right sidebar", "Mostrar u ocultar la barra lateral derecha";
    OpenRightSidebar => "Open right sidebar", "Abrir la barra lateral derecha";
    CollapseRightSidebar => "Collapse right sidebar", "Contraer la barra lateral derecha";
    ResizeRightSidebar => "Resize right sidebar", "Cambiar el tamaño de la barra lateral derecha";
    RightViews => "Sidebar views", "Vistas de la barra lateral";
    RightBacklinks => "Backlinks", "Enlaces entrantes";
    RightOutgoing => "Outgoing links", "Enlaces salientes";
    RightTags => "Tags", "Etiquetas";
    RightOutline => "Outline", "Esquema";
    LinkedMentions => "Linked mentions", "Menciones enlazadas";
    UnlinkedMentions => "Unlinked mentions", "Menciones sin enlazar";
    LinkMention => "Link", "Enlazar";
    NoBacklinks => "No backlinks found.", "No se encontraron enlaces entrantes.";
    NoUnlinkedMentions => "No unlinked mentions found.", "No se encontraron menciones sin enlazar.";
    MentionOne => "{} mention", "{} mención";
    MentionMany => "{} mentions", "{} menciones";
    ShowMore => "Show more", "Mostrar más";
    LineNumber => "line {}", "línea {}";
    NoNoteOpen => "No note open", "No hay ninguna nota abierta";
    NoOutgoing => "No outgoing links found.", "No se encontraron enlaces salientes.";
    Unresolved => "unresolved", "sin resolver";
    NoTags => "No tags found.", "No se encontraron etiquetas.";
    TagNotesOne => "{} note", "{} nota";
    TagNotesMany => "{} notes", "{} notas";
    NoHeadings => "No headings found.", "No se encontraron encabezados.";
    UntitledHeading => "Untitled", "Sin título";

    // Study
    StudySession => "Study session", "Sesión de estudio";
    StudyLoading => "Loading cards", "Cargando tarjetas";
    StudyCouldNotStart => "Could not start the session", "No se pudo iniciar la sesión";
    StudyWholeVault => "Whole vault", "Toda la bóveda";
    StudyReview => "Review", "Repasar";
    StudyQuickReview => "Quick review", "Repaso rápido";
    StudyMockExam => "Mock exam", "Simulacro";
    StudyNoCards => "No cards to review", "No hay tarjetas para repasar";
    StudyNothingDue => "Nothing is due. {} reviewed cards are scheduled for later.",
        "No hay nada pendiente. {} tarjetas repasadas están programadas para más adelante.";
    StudyNoteHasNoCards => "This note has no flashcards. Tag it #flashcards and write Question :: Answer.",
        "Esta nota no tiene tarjetas. Etiquétala con #flashcards y escribe Pregunta :: Respuesta.";
    StudyVaultHasNoCards => "No note in this vault is tagged #flashcards.",
        "Ninguna nota de esta bóveda tiene la etiqueta #flashcards.";
    StudySubjectHasNoCards => "No flashcards match this subject.",
        "Ninguna tarjeta coincide con esta materia.";
    StudyNotesUnread => "{} notes could not be read.", "No se pudieron leer {} notas.";
    StudyNoCard => "No card", "No hay tarjeta";
    StudyOpenNote => "Open note", "Abrir nota";
    StudySaving => "Saving", "Guardando";
    StudyShowAnswer => "Show answer", "Mostrar respuesta";
    StudyCardsLeft => "{} cards left the session because their note changed.",
        "{} tarjetas salieron de la sesión porque su nota cambió.";
    StudyReviewNotSaved => "Review not saved: {}", "Repaso no guardado: {}";
    StudySomeNotSaved => "Some reviews were not saved: {}", "Algunos repasos no se guardaron: {}";
    StudyRetry => "Retry", "Reintentar";
    StudyRetrySave => "Retry save", "Reintentar guardado";
    StudyDiscard => "Discard", "Descartar";
    StudyCardKeys => "o open note   esc close", "o abrir nota   esc cerrar";
    StudyAgain => "Again", "Otra vez";
    StudyHard => "Hard", "Difícil";
    StudyGood => "Good", "Bien";
    StudyEasy => "Easy", "Fácil";
    StudyReviewed => "Reviewed {} cards", "{} tarjetas repasadas";
    StudyMockScore => "Score: {}", "Resultado: {}";
    StudyTimeUp => "Time is up.", "Se acabó el tiempo.";
    StudyScheduleUnchanged => "These answers do not change the review schedule.",
        "Estas respuestas no cambian el calendario de repaso.";
    StudyDone => "Done", "Listo";
    StudySavingRatings => "Saving {} study ratings", "Guardando {} calificaciones de estudio";
    StudyUnsavedClosing => "{} study ratings are not saved. The window closes when they are.",
        "{} calificaciones de estudio no están guardadas. La ventana se cierra cuando lo estén.";
    StudyUnsavedRatings => "{} study ratings are not saved", "{} calificaciones de estudio no están guardadas";
    StudyUnsavedTitle => "Unsaved study ratings", "Calificaciones de estudio sin guardar";
    StudyNoCardsInVault => "No flashcards in this vault", "No hay tarjetas en esta bóveda";
    StudyDueCount => "{} due", "{} pendientes";
    StudyNewCount => "{} new", "{} nuevas";
    StudyLaterCount => "{} later", "{} más adelante";
    StudyCouldNotCount => "Could not count cards: {}", "No se pudieron contar las tarjetas: {}";
    StudyOpenNoteFirst => "Open a note to study its flashcards", "Abre una nota para estudiar sus tarjetas";
    StudyFilterTitle => "Study a subject", "Estudiar una materia";
    StudyScopeExample => "Folder/, #tag, Note.md", "Carpeta/, #etiqueta, Nota.md";
    StudyFilterEmpty => "Name a folder, a #tag or a note to study.",
        "Indica una carpeta, una #etiqueta o una nota para estudiar.";
    StudyExams => "Exams", "Exámenes";
    StudyNoExams => "No exams yet.", "Aún no hay exámenes.";
    StudyExamName => "Exam name", "Nombre del examen";
    StudyExamDate => "Exam date", "Fecha del examen";
    StudyExamScope => "Exam scope", "Alcance del examen";
    StudyAddExam => "Add exam", "Añadir examen";
    StudyExamNeedsName => "An exam needs a name.", "Un examen necesita un nombre.";
    StudyExamNeedsDate => "Write the date as YYYY-MM-DD.", "Escribe la fecha como AAAA-MM-DD.";
    StudyExamNeedsScope => "Name the folders, #tags or notes the exam covers.",
        "Indica las carpetas, #etiquetas o notas que cubre el examen.";
    StudyExamPast => "The exam date has passed", "La fecha del examen ya pasó";
    StudyExamToday => "Today", "Hoy";
    StudyDaysLeft => "{} days left", "Faltan {} días";
    StudyNewPerDay => "{} new a day", "{} nuevas por día";
    StudyDueToday => "{} due today", "{} pendientes hoy";
    StudyBehind => "Behind plan: {} new cards will not fit the daily limit before the exam.",
        "Atrasado: {} tarjetas nuevas no caben en el límite diario antes del examen.";
    StudyProgress => "Progress", "Progreso";
    StudyStreak => "Day streak", "Racha de días";
    StudyReviewsToday => "Reviews today", "Repasos hoy";
    StudyRetention => "Retention, last 30 days", "Retención, últimos 30 días";
    StudyCardStates => "New / learning / mature", "Nuevas / en aprendizaje / maduras";
    StudyMostFailed => "Most failed", "Más falladas";
    StudyCommandNote => "Study: Review flashcards in this note", "Estudio: Repasar las tarjetas de esta nota";
    StudyCommandQuick => "Study: Quick review of this note", "Estudio: Repaso rápido de esta nota";
    StudyCommandVault => "Study: Review flashcards in the vault", "Estudio: Repasar las tarjetas de la bóveda";
    StudyCommandPlanner => "Study: Open exams and progress", "Estudio: Abrir exámenes y progreso";
    StudyCommandDue => "Study: Show due card count", "Estudio: Mostrar tarjetas pendientes";
    StudyCommandRetry => "Study: Retry unsaved ratings", "Estudio: Reintentar calificaciones sin guardar";
    StudyCommandDiscard => "Study: Discard unsaved ratings", "Estudio: Descartar calificaciones sin guardar";

    // Find and replace, wikilink suggestions
    FindCommand => "Find in current note", "Buscar en la nota actual";
    ReplaceCommand => "Find and replace in current note", "Buscar y reemplazar en la nota actual";
    FindInNote => "Find in note", "Buscar en la nota";
    Find => "Find", "Buscar";
    ReplaceWith => "Replace", "Reemplazar";
    ReplaceOne => "Replace", "Reemplazar";
    ReplaceAll => "Replace all", "Reemplazar todo";
    ToggleReplace => "Toggle replace", "Mostrar u ocultar reemplazar";
    MatchCase => "Match case", "Coincidir mayúsculas y minúsculas";
    PreviousMatch => "Previous match", "Coincidencia anterior";
    NextMatch => "Next match", "Coincidencia siguiente";
    CloseFind => "Close find", "Cerrar la búsqueda";
    NoMatches => "No matches", "Sin coincidencias";
    LinkSuggestions => "Link suggestions", "Sugerencias de enlaces";

    // Study counts that read differently in the singular
    StudyNothingDueOne => "Nothing is due. {} reviewed card is scheduled for later.",
        "No hay nada pendiente. {} tarjeta repasada está programada para más adelante.";
    StudyNotesUnreadOne => "{} note could not be read.", "No se pudo leer {} nota.";
    StudyCardsLeftOne => "{} card left the session because its note changed.",
        "{} tarjeta salió de la sesión porque su nota cambió.";
    StudyReviewedOne => "Reviewed {} card", "{} tarjeta repasada";
    StudyDaysLeftOne => "{} day left", "Queda {} día";
    StudyBehindOne => "Behind plan: {} new card will not fit the daily limit before the exam.",
        "Atrasado: {} tarjeta nueva no cabe en el límite diario antes del examen.";
    StudyUnsavedRatingOne => "{} study rating is not saved", "{} calificación de estudio no está guardada";
    StudySavingRatingOne => "Saving {} study rating", "Guardando {} calificación de estudio";
    StudyUnsavedClosingOne => "{} study rating is not saved. The window closes when it is.",
        "{} calificación de estudio no está guardada. La ventana se cierra cuando lo esté.";
    StudyUnsavedTitleOne => "Unsaved study rating", "Calificación de estudio sin guardar";

    // Study errors from the worker and the files it reads
    StudyWorkerFailed => "Could not start the study worker", "No se pudo iniciar el trabajador de estudio";
    StudyNoteNotText => "The note is not valid text.", "La nota no es texto válido.";
    StudyLogNotText => "The review log is not valid text.", "El registro de repasos no es texto válido.";
    StudyFileKeptChanging => "The file kept changing while it was written.",
        "El archivo siguió cambiando mientras se escribía.";

    // Study card labels and key hints
    StudyKeySpace => "space", "espacio";
    StudyTimeLeft => "{} left", "Queda {}";
    StudyQuestion => "Question", "Pregunta";
    StudyAnswer => "Answer", "Respuesta";
    StudyCloze => "Cloze", "Huecos";
    StudyClozeBlank => "Hidden text", "Texto oculto";
    StudyEmbedMissing => "Missing embed {}", "Incrustación ausente {}";
    StudyEmbedAudio => "Audio", "Audio";
    StudyEmbedVideo => "Video", "Vídeo";
    StudyEmbedNote => "Note", "Nota";
    StudyEmbedFile => "File", "Archivo";

    // Study settings
    PageStudy => "Study", "Estudio";
    StudySettingsTitle => "Study", "Estudio";
    StudyDailyNewCards => "New cards per day", "Tarjetas nuevas al día";
    StudyDailyNewCardsHelp => "New cards a session introduces each day.",
        "Tarjetas nuevas que introduce cada sesión al día.";
    StudyTargetRetention => "Desired retention", "Retención deseada";
    StudyTargetRetentionHelp => "How much you aim to remember when a card comes due.",
        "Cuánto pretendes recordar cuando una tarjeta vuelve.";
    StudyExamRetention => "Final-week exam retention", "Retención del examen en la última semana";
    StudyExamRetentionHelp => "Target for the week before an exam.",
        "Objetivo para la semana antes de un examen.";
    StudyTargets => "Review targets", "Objetivos de repaso";
    StudyRetentionNoteTitle => "How Study schedules cards", "Cómo programa las tarjetas el modo Estudio";
    StudyRetentionNote => "A session starts with the new cards still allowed today and then shows every card that is due. Desired retention is the share of reviews you want to remember when a card comes back. In the final week before an exam the target rises to the exam retention so the last reviews land closer to the exam day.",
        "Una sesión empieza con las tarjetas nuevas que aún caben hoy y después muestra todas las que tocan. La retención deseada es la proporción de repasos que quieres recordar cuando una tarjeta vuelve. En la última semana antes de un examen el objetivo sube a la retención del examen para que los últimos repasos caigan más cerca del día del examen.";
    StudyCardOne => "{} card", "{} tarjeta";
    StudyCardMany => "{} cards", "{} tarjetas";

    // Vim mode: the status badge, the command and Settings → Vim
    ToggleVim => "Toggle Vim mode", "Activar o desactivar el modo Vim";
    VimEnabled => "Vim mode on", "Modo Vim activado";
    VimDisabled => "Vim mode off", "Modo Vim desactivado";
    VimModeNormal => "NORMAL", "NORMAL";
    VimModeInsert => "INSERT", "INSERTAR";
    VimModeVisual => "VISUAL", "VISUAL";
    VimModeVisualLine => "V-LINE", "V-LÍNEA";
    VimModeReplace => "REPLACE", "REEMPLAZAR";
    VimModeRead => "READ", "LECTURA";
    VimModeNav => "NAV", "NAV";
    VimModeVim => "VIM", "VIM";
    VimModeBadge => "Vim mode: {}", "Modo Vim: {}";
    VimCopied => "Copied the selection", "Selección copiada";
    VimOpenSettings => "Vim settings", "Ajustes de Vim";
    PageVim => "Vim", "Vim";
    SettingsVimSummary => "Modal editing, reading and explorer motions, and your own key mappings.",
        "Edición modal, movimientos de lectura y del explorador, y tus propios atajos.";
    VimSectionMode => "Vim mode", "Modo Vim";
    VimEnable => "Enable Vim mode", "Activar modo Vim";
    VimEnableHelp => "Use Vim keys to edit, read and move around the vault. Off by default.",
        "Usa las teclas de Vim para editar, leer y moverte por la bóveda. Desactivado por defecto.";
    VimContexts => "Where Vim works", "Dónde funciona Vim";
    VimEditorMotions => "Editor", "Editor";
    VimEditorMotionsHelp => "Normal, Insert and Visual mode in Live Preview and Source mode.",
        "Modos Normal, Insertar y Visual en Vista previa en vivo y en el modo Código fuente.";
    VimReadingMotions => "Reading view", "Vista de lectura";
    VimReadingMotionsHelp => "Scroll with j and k, jump with gg, G, ]] and [[, and press i to edit.",
        "Desplázate con j y k, salta con gg, G, ]] y [[, y pulsa i para editar.";
    VimNavigationMotions => "File explorer", "Explorador de archivos";
    VimNavigationMotionsHelp => "Move with j and k, open with l or o, collapse with h, and Esc back to the note.",
        "Muévete con j y k, abre con l u o, contrae con h, y vuelve a la nota con Esc.";
    VimBehavior => "Behavior", "Comportamiento";
    VimStartInsert => "Start in Insert mode", "Empezar en modo Insertar";
    VimStartInsertHelp => "Open notes ready to type instead of in Normal mode.",
        "Abre las notas listas para escribir en lugar de en modo Normal.";
    VimSystemClipboard => "Use the system clipboard", "Usar el portapapeles del sistema";
    VimSystemClipboardHelp => "y copies and p pastes through the clipboard other apps share.",
        "y copia y p pega a través del portapapeles que comparten las demás apps.";
    VimShowIndicator => "Show mode in the status bar", "Mostrar el modo en la barra de estado";
    VimShowIndicatorHelp => "A badge with the current mode and any unfinished command.",
        "Una etiqueta con el modo actual y cualquier comando sin terminar.";
    VimEscapeSequence => "Insert-mode escape", "Salida del modo Insertar";
    VimEscapeSequenceHelp => "Two keys typed quickly that leave Insert mode, such as jk. Empty turns it off.",
        "Dos teclas pulsadas rápido que salen del modo Insertar, como jk. Vacío lo desactiva.";
    VimEscapeInvalid => "Use two printable characters without spaces, such as jk.",
        "Usa dos caracteres imprimibles sin espacios, como jk.";
    VimEscapeTimeout => "Key sequence timeout", "Tiempo de espera entre teclas";
    VimEscapeTimeoutHelp => "How long Vim waits for the next key of an escape or a mapping.",
        "Cuánto espera Vim la siguiente tecla de una salida o de un atajo.";
    VimScrollStep => "Reading scroll step", "Paso de desplazamiento en lectura";
    VimScrollStepHelp => "Lines j and k scroll in the reading view.",
        "Líneas que desplazan j y k en la vista de lectura.";
    VimHalfPage => "Half-page scroll", "Desplazamiento de media página";
    VimHalfPageHelp => "Share of the view Ctrl+D and Ctrl+U move.",
        "Parte de la vista que mueven Ctrl+D y Ctrl+U.";
    VimLineOne => "{} line", "{} línea";
    VimLineMany => "{} lines", "{} líneas";
    VimKeymaps => "Custom key mappings", "Atajos personalizados";
    VimKeymapsHelp => "Map keys in Vim notation, such as H, gp or <C-d>, to keys or an action. An empty target unbinds a default.",
        "Asigna teclas en notación de Vim, como H, gp o <C-d>, a otras teclas o a una acción. Un destino vacío desactiva un atajo por defecto.";
    VimKeymapContext => "Mapping context", "Contexto del atajo";
    VimContextNormal => "Normal", "Normal";
    VimContextVisual => "Visual", "Visual";
    VimContextInsert => "Insert", "Insertar";
    VimContextReading => "Reading", "Lectura";
    VimContextNavigation => "Explorer", "Explorador";
    VimKeymapKeys => "Keys", "Teclas";
    VimKeymapTarget => "Target", "Destino";
    VimKeymapKeysPlaceholder => "e.g. H or <C-d>", "p. ej. H o <C-d>";
    VimKeymapTargetPlaceholder => "e.g. ^ or scroll_down", "p. ej. ^ o scroll_down";
    VimKeymapAdd => "Add mapping", "Añadir atajo";
    VimKeymapRemove => "Remove", "Quitar";
    VimKeymapRemoveNamed => "Remove mapping {}", "Quitar el atajo {}";
    VimKeymapReset => "Clear mappings", "Borrar atajos";
    VimKeymapEmpty => "No custom mappings in this context yet.", "Aún no hay atajos personalizados en este contexto.";
    VimKeymapInvalid => "Invalid key notation: {}", "Notación de teclas no válida: {}";
    VimKeymapNeedsKeys => "Type the keys to map first.", "Escribe primero las teclas del atajo.";
    VimKeymapUnbound => "unbound", "sin asignar";
    VimActions => "Available actions", "Acciones disponibles";
    VimActionsHelp => "Press an action to use it as the target. Defaults are shown beside each one.",
        "Pulsa una acción para usarla como destino. Junto a cada una se muestra su atajo por defecto.";

    // AI settings and commands
    PageAi => "AI", "IA";
    SettingsAiSummary => "Provider, model, agent, study style and privacy.", "Proveedor, modelo, agente, estilo de estudio y privacidad.";
    AiSettingsAssistant => "Assistant", "Asistente";
    AiSettingsAccount => "ChatGPT account", "Cuenta de ChatGPT";
    AiSettingsEnable => "Enable AI", "Activar IA";
    AiSettingsSignIn => "Sign in with ChatGPT", "Iniciar sesión con ChatGPT";
    AiSettingsModel => "Model", "Modelo";
    AiOpenCommand => "AI: Open assistant", "IA: Abrir asistente";
    AiSuggestCommand => "AI: Suggest flashcards from note", "IA: Sugerir tarjetas de esta nota";
    AiFolderCardsCommand => "AI: Flashcards from a folder", "IA: Tarjetas de una carpeta";
    AiSignInCommand => "AI: Sign in with ChatGPT", "IA: Iniciar sesión con ChatGPT";
    AiSignOutCommand => "AI: Sign out", "IA: Cerrar sesión";
    CommandAiInline => "AI inline edit", "Edición inline con IA";
    CommandAiNewChat => "New AI chat", "Nuevo chat de IA";
    CommandAiToggleMode => "Toggle Ask / Agent mode", "Cambiar modo Preguntar / Agente";
    CommandAiExplainCard => "Explain card with AI", "Explicar tarjeta con IA";
    CommandAiWeakTopics => "Practice weak topics with AI", "Practicar puntos débiles con IA";

    // PDF viewer
    PdfViewer => "PDF viewer", "Visor de PDF";
    PdfPage => "Page", "Página";
    PdfPreviousPage => "Previous page", "Página anterior";
    PdfNextPage => "Next page", "Página siguiente";
    PdfFitWidth => "Fit width", "Ajustar al ancho";
    PdfFit => "Fit", "Ajustar";
    PdfZoomIn => "Zoom in", "Acercar";
    PdfZoomOut => "Zoom out", "Alejar";
    PdfOpenExternally => "Open externally", "Abrir externamente";
    PdfOpenInTab => "Open in tab", "Abrir en pestaña";
    PdfAdaptTheme => "Adapt to theme", "Adaptar al tema";
    PdfOriginalColors => "Original page colors", "Colores originales";
    PdfLoadingPage => "Rendering page...", "Procesando la página...";
    PdfMissingTools => "Showing PDFs needs poppler: install pdftoppm and pdfinfo.",
        "Para mostrar PDFs hace falta poppler: instala pdftoppm y pdfinfo.";
    PdfUnreadable => "Margen could not read this PDF.", "Margen no pudo leer este PDF.";
    PdfRefused => "This file is missing or outside the vault, so Margen does not open it.",
        "Este archivo falta o está fuera de la bóveda, así que Margen no lo abre.";

    // Wave 1 commands
    ToggleZenMode => "Toggle Zen mode", "Alternar el modo Zen";

    // Interface zoom
    ZoomIn => "Zoom in", "Acercar";
    ZoomOut => "Zoom out", "Alejar";
    ResetZoom => "Reset zoom", "Restablecer el zoom";
    ZoomLevel => "Zoom", "Zoom";
    ToggleBookmarks => "Toggle bookmarks", "Mostrar u ocultar marcadores";
    ToggleNoteBookmark => "Toggle note bookmark", "Añadir o quitar marcador de la nota";
    PinCurrentSearch => "Pin current search", "Guardar la búsqueda actual";
    OpenBookmarks => "Open bookmarks", "Abrir marcadores";
    InsertTemplate => "Insert template", "Insertar plantilla";
    OpenTrash => "Restore from trash", "Restaurar de la papelera";
    OpenSyncPanel => "Open the sync panel", "Abrir el panel de sincronización";
    SyncHistoryCommand => "GitHub: Note history", "GitHub: Historial de la nota";
    OpenFlashcardsPanel => "Study: Open flashcards panel", "Estudio: Abrir panel de tarjetas";

    // Source mode
    SourceMode => "Source mode", "Modo fuente";
    ToggleSourceMode => "Toggle source mode", "Alternar el modo fuente";
    LivePreviewMode => "Live preview", "Vista previa en vivo";
    ReadingModeShort => "Reading", "Lectura";

    // Vault switcher
    VaultSwitcherTitle => "Switch vault", "Cambiar de bóveda";
    RecentVaults => "Recent vaults", "Bóvedas recientes";
    OpenFolderPlaceholder => "Open a folder...", "Abrir una carpeta...";
    OpenVault => "Open vault", "Abrir bóveda";
    CurrentVault => "Current", "Actual";
    VaultNotFound => "Vault not found", "Bóveda no encontrada";
    VaultCouldNotOpen => "This vault could not be opened", "No se pudo abrir esta bóveda";
    NoVaultOpen => "No vault open", "No hay ninguna bóveda abierta";
    OpenVaultHelp => "Open a folder to use as your vault. Your notes stay as Markdown files in that folder.",
        "Abre una carpeta para usarla como bóveda. Tus notas se guardan como archivos Markdown en esa carpeta.";
    BrowseFolders => "Browse folders", "Explorar carpetas";
    BrowseFoldersFailed => "Could not open the folder picker. Enter the folder path instead.",
        "No se pudo abrir el selector. Escribe la ruta de la carpeta.";
    OpenAnotherVault => "Open another vault", "Abrir otra bóveda";
    NoNotesYet => "No notes yet", "Aún no hay notas";

    // Graph filters
    GraphGlobal => "Global", "Global";
    GraphLocal => "Local", "Local";
    GraphDepth => "Depth", "Profundidad";
    GraphFolder => "Folder", "Carpeta";
    GraphTag => "Tag", "Etiqueta";
    GraphAll => "All", "Todas";
    GraphColorByFolder => "Color by folder", "Color por carpeta";
    OpenLocalGraph => "Open local graph", "Abrir grafo local";

    // Settings: motion and hotkey presets
    SettingsMotion => "Motion", "Movimiento";
    SettingsMotionSummary => "How much the interface animates.", "Cuánto se anima la interfaz.";
    MotionFull => "Full", "Completa";
    MotionReduced => "Reduced", "Reducida";
    MotionOff => "Off", "Sin animación";
    HotkeyPresetLabel => "Shortcut preset", "Preajuste de atajos";
    HotkeyPresetSection => "Presets", "Preajustes";
    HotkeyPresetSummary => "Start from Obsidian or VS Code shortcuts.",
        "Empieza con los atajos de Obsidian o VS Code.";
    PresetObsidian => "Obsidian", "Obsidian";
    PresetVsCode => "VS Code", "VS Code";

    // Study calendar
    StudyCalendar => "Calendar", "Calendario";
    StudyList => "List", "Lista";
    PrevMonth => "Previous month", "Mes anterior";
    NextMonth => "Next month", "Mes siguiente";

    // Sync status bar
    SyncStatusSynced => "Synced", "Sincronizado";
    SyncStatusSyncing => "Syncing", "Sincronizando";
    SyncStatusPending => "{} pending", "{} pendientes";
    SyncStatusConflict => "{} conflict", "{} conflicto";
    SyncStatusConflicts => "{} conflicts", "{} conflictos";
    SyncStatusOffline => "Offline", "Sin conexión";
    SyncStatusError => "Sync error", "Error de sincronización";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_text_in_both_languages() {
        for key in Msg::ALL {
            assert!(!key.en().is_empty(), "{key:?} has no English text");
            assert!(
                key.es().is_some_and(|text| !text.is_empty()),
                "{key:?} has no Spanish text"
            );
        }
    }

    #[test]
    fn templates_keep_their_placeholder_in_both_languages() {
        for key in Msg::ALL {
            let en = in_language(Lang::En, *key).matches("{}").count();
            let es = in_language(Lang::Es, *key).matches("{}").count();
            assert_eq!(en, es, "{key:?} placeholder count differs");
            assert!(en <= 1, "{key:?} has more than one placeholder");
        }
    }

    #[test]
    fn the_wave_one_commands_have_a_name_in_both_languages() {
        let commands = [
            (
                "app:toggle-zen-mode",
                "Toggle Zen mode",
                "Alternar el modo Zen",
            ),
            ("app:help", "Help", "Ayuda"),
            (
                "bookmarks:toggle",
                "Toggle bookmarks",
                "Mostrar u ocultar marcadores",
            ),
            ("bookmarks:open", "Open bookmarks", "Abrir marcadores"),
            ("templates:insert", "Insert template", "Insertar plantilla"),
            (
                "trash:open",
                "Restore from trash",
                "Restaurar de la papelera",
            ),
            (
                "sync:open",
                "Open the sync panel",
                "Abrir el panel de sincronización",
            ),
            (
                "study:flashcards-panel",
                "Study: Open flashcards panel",
                "Estudio: Abrir panel de tarjetas",
            ),
            (
                "markdown:source-mode",
                "Toggle source mode",
                "Alternar el modo fuente",
            ),
            ("graph:local", "Open local graph", "Abrir grafo local"),
            ("vault:switch", "Switch vault", "Cambiar de bóveda"),
        ];
        set(Language::En);
        for (id, en, _) in commands {
            assert_eq!(command_name(id, "fallback"), en, "{id}");
        }
        set(Language::Es);
        for (id, _, es) in commands {
            assert_eq!(command_name(id, "fallback"), es, "{id}");
        }
        set(Language::En);
        assert_eq!(command_name("unknown:command", "Fallback"), "Fallback");
    }

    #[test]
    fn the_ai_commands_have_a_name_in_both_languages() {
        use core_config::commands as ids;
        let commands = [
            (ids::AI_INLINE, "AI inline edit", "Edición inline con IA"),
            (ids::AI_NEW_CHAT, "New AI chat", "Nuevo chat de IA"),
            (
                ids::AI_TOGGLE_MODE,
                "Toggle Ask / Agent mode",
                "Cambiar modo Preguntar / Agente",
            ),
            (
                "ai:explain-card",
                "Explain card with AI",
                "Explicar tarjeta con IA",
            ),
            (
                "ai:weak-topics",
                "Practice weak topics with AI",
                "Practicar puntos débiles con IA",
            ),
        ];
        set(Language::En);
        for (id, en, _) in commands {
            assert_eq!(command_name(id, "fallback"), en, "{id}");
        }
        set(Language::Es);
        for (id, _, es) in commands {
            assert_eq!(command_name(id, "fallback"), es, "{id}");
        }
        set(Language::En);
    }

    #[test]
    fn a_missing_translation_falls_back_to_english() {
        // An entry written without a Spanish text has `es() == None` and reads as English.
        assert_eq!(in_language(Lang::Es, Msg::Help), "Ayuda");
        assert_eq!(fill(Msg::NewTab, "x"), "New tab");
        set(Language::Es);
        assert_eq!(t(Msg::NewTab), "Nueva pestaña");
        assert_eq!(fill(Msg::CloseTabNamed, "Nota"), "Cerrar Nota");
        set(Language::En);
    }
}
