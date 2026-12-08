//! English and Spanish text for the sync panel's history and connection checks.
//!
//! The catalog in [`crate::i18n`] owns the shell's shared messages; these labels belong to the
//! GitHub panel and are kept here so a new panel string lands with both languages. Every helper
//! reads the active language at call time, and app errors are localized here rather than on a
//! task thread, whose language is always the default.

use core_github::PairingScopeReport;

use super::connect::BranchError;
use super::engine::{Progress, SyncWarning};
use super::history::{RestoreError, VersionError};
use super::{OAuthFailure, Pending, SyncStatus, SyncSummary};
use crate::i18n::{Lang, active};

/// The language of the UI thread.
fn lang() -> Lang {
    active()
}

macro_rules! labels {
    ($($(#[$meta:meta])* $variant:ident => $en:literal, $es:literal;)*) => {
        /// One label of the sync panel.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Label {
            $($(#[$meta])* $variant),*
        }

        impl Label {
            /// The text in the active language.
            pub fn text(self) -> &'static str {
                match lang() {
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
    Title => "GitHub sync", "Sincronización con GitHub";
    NeedsVault => "Open a vault before connecting it to GitHub.", "Abre una bóveda antes de conectarla a GitHub.";
    OpeningVault => "Opening the vault…", "Abriendo la bóveda…";
    ChooseRepo => "1. Choose a private repository", "1. Elige un repositorio privado";
    RepoHelp => "Use an existing private repository or create one on GitHub. Enter its owner and name below.",
        "Usa un repositorio privado existente o crea uno en GitHub. Escribe abajo su propietario y nombre.";
    NewRepo => "Create a repository on GitHub", "Crear un repositorio en GitHub";
    Repository => "Repository", "Repositorio";
    RepoFormat => "owner/name", "propietario/nombre";
    Branch => "Branch", "Rama";
    RepoRequired => "Enter the repository as owner/name.", "Introduce el repositorio con el formato propietario/nombre.";
    RepoInvalid => "Use owner/name, for example margen/notes.", "Usa propietario/nombre, por ejemplo margen/notas.";
    BranchRequired => "Enter a branch, such as main.", "Introduce una rama, por ejemplo main.";
    RepoSaved => "Repository saved", "Repositorio guardado";
    Authorize => "2. Authorize Margen", "2. Autoriza Margen";
    InstallHelp => "On GitHub, install the Margen GitHub App for the repository you chose. Then get a code here to authorize your account.",
        "En GitHub, instala la aplicación Margen en el repositorio que elegiste. Luego obtén aquí un código para autorizar tu cuenta.";
    CustomInstallHelp => "Install your configured GitHub App for this repository, then get a code to authorize your account.",
        "Instala la aplicación de GitHub configurada para este repositorio. Luego obtén un código para autorizar tu cuenta.";
    OAuthHelp => "Get a code here to authorize your GitHub account in your browser.",
        "Obtén aquí un código para autorizar tu cuenta de GitHub en el navegador.";
    InstallApp => "Install Margen on GitHub", "Instalar Margen en GitHub";
    GetCode => "Get a GitHub code", "Obtener un código de GitHub";
    ContactingGitHub => "Contacting GitHub", "Conectando con GitHub";
    RequestingCode => "Waiting for GitHub to issue a code. You can cancel and try again.",
        "Esperando el código de GitHub. Puedes cancelar y volver a intentarlo.";
    EnterCode => "Enter this code on github.com/login/device and approve access. Then return to Margen.",
        "Introduce este código en github.com/login/device y autoriza el acceso. Luego vuelve a Margen.";
    OpenCodePage => "Open github.com/login/device", "Abrir github.com/login/device";
    CopyCode => "Copy code", "Copiar código";
    CodeCopied => "Code copied", "Código copiado";
    CopyFailed => "Could not copy the code. Enter it manually on GitHub.", "No se pudo copiar el código. Introdúcelo manualmente en GitHub.";
    BrowserFailed => "Could not open the browser. Open {} manually.", "No se pudo abrir el navegador. Abre {} manualmente.";
    WaitingAuthorization => "Waiting for authorization", "Esperando la autorización";
    AutoContinue => "Margen continues automatically after you approve access.",
        "Margen continúa automáticamente cuando autorizas el acceso.";
    CodeExpired => "The code expired. Get a new GitHub code to try again.",
        "El código caducó. Obtén un nuevo código de GitHub para volver a intentarlo.";
    AuthorizationDeclined => "Authorization was declined. Get a new code to try again, or use a token.",
        "Se rechazó la autorización. Obtén otro código para volver a intentarlo o usa un token.";
    Cancel => "Cancel", "Cancelar";
    Close => "Close the sync panel", "Cerrar el panel de sincronización";
    TokenHelp => "No GitHub App needed: create a fine-grained token for only this repository with Contents read and write access. Paste it here.",
        "Sin instalar la aplicación: crea un token de grano fino solo para este repositorio con permiso de lectura y escritura de Contents (Contenido). Pégalo aquí.";
    CreateToken => "Create a fine-grained token", "Crear un token de grano fino";
    LoadingLink => "Loading saved connection", "Cargando la conexión guardada";
    SavingConnection => "Updating connection", "Actualizando la conexión";
    Connected => "Connected", "Conectada";
    Account => "Account", "Cuenta";
    SignedInAs => "Signed in as {}", "Sesión iniciada como {}";
    SignedIn => "Signed in", "Sesión iniciada";
    SignOut => "Sign out", "Cerrar sesión";
    SignedOut => "Signed out", "Sesión cerrada";
    SignInFirst => "Sign in with GitHub first.", "Primero inicia sesión con GitHub.";
    LastSync => "Last sync", "Última sincronización";
    Never => "Never", "Nunca";
    JustNow => "Just now", "Hace un momento";
    MinuteAgo => "1 minute ago", "Hace 1 minuto";
    MinutesAgo => "{} minutes ago", "Hace {} minutos";
    HourAgo => "1 hour ago", "Hace 1 hora";
    HoursAgo => "{} hours ago", "Hace {} horas";
    DayAgo => "1 day ago", "Hace 1 día";
    DaysAgo => "{} days ago", "Hace {} días";
    LocalChanges => "Local changes", "Cambios locales";
    PendingUnknown => "Not counted yet", "Aún sin contar";
    PendingCounting => "Counting local changes…", "Contando cambios locales…";
    PendingFailed => "Could not count local changes", "No se pudieron contar los cambios locales";
    NoPending => "No local changes", "No hay cambios locales";
    PendingCount => "{} not synced yet", "{} sin sincronizar";
    OneNew => "1 new", "1 nuevo";
    NewCount => "{} new", "{} nuevos";
    OneEdited => "1 edited", "1 editado";
    EditedCount => "{} edited", "{} editados";
    OneDeleted => "1 deleted", "1 eliminado";
    DeletedCount => "{} deleted", "{} eliminados";
    Result => "Last result", "Último resultado";
    UpToDate => "Already up to date", "Ya está al día";
    OneSent => "1 sent", "1 enviado";
    SentCount => "{} sent", "{} enviados";
    OneReceived => "1 received", "1 recibido";
    ReceivedCount => "{} received", "{} recibidos";
    OneRemoved => "1 removed", "1 retirado";
    RemovedCount => "{} removed", "{} retirados";
    OneCopy => "1 conflict copy kept", "Se conservó 1 copia en conflicto";
    CopyCount => "{} conflict copies kept", "Se conservaron {} copias en conflicto";
    NotAllApplied => "See sync details below", "Consulta los detalles abajo";
    SyncNotes => "Details from the last sync", "Detalles de la última sincronización";
    PendingNext => "These changes are still local. Check any details below. Save any edits before syncing again.",
        "Estos cambios siguen en tu bóveda. Revisa los detalles si aparecen abajo. Guarda tus cambios antes de sincronizar de nuevo.";
    ConflictNext => "Open a copy to compare both versions. Choose which to keep, then sync again.",
        "Abre una copia para comparar ambas versiones. Elige cuál conservar y vuelve a sincronizar.";
    ConflictTrash => "The version you do not choose stays in the vault’s trash.",
        "La versión que no elijas se conserva en la papelera de la bóveda.";
    ReviewConflict => "Review conflict: {}", "Revisar conflicto: {}";
    ReadVault => "Reading local files…", "Leyendo archivos locales…";
    CheckGitHub => "Checking GitHub and reading the branch…", "Consultando GitHub y leyendo la rama…";
    Compare => "Comparing the vault with GitHub…", "Comparando la bóveda con GitHub…";
    UploadingCount => "Preparing the upload: {done}/{total} files", "Preparando el envío: {done}/{total} archivos";
    Publish => "Publishing the changes to GitHub…", "Publicando los cambios en GitHub…";
    DownloadingCount => "Receiving changes: {done}/{total} files checked", "Recibiendo cambios: {done}/{total} archivos procesados";
    Finalize => "Saving sync state locally…", "Guardando el estado de sincronización…";
    CanKeepWorking => "You can close this panel and keep editing. Sync continues in the background.",
        "Puedes cerrar este panel y seguir editando. La sincronización continúa en segundo plano.";
    FirstSync => "Start a sync to compare this folder with GitHub. The first sync may take several minutes.",
        "Sincroniza para comparar esta carpeta con GitHub. La primera sincronización puede tardar varios minutos.";
    Syncing => "Syncing", "Sincronizando";
    SyncNow => "Sync now", "Sincronizar ahora";
    SyncStopped => "Sync stopped", "Sincronización detenida";
    RetrySync => "Retry sync", "Reintentar sincronización";
    RetryAuthorization => "Get a new code or create a new token to try again.", "Obtén otro código o crea un token nuevo para volver a intentarlo.";
    RetryGitHub => "Check your connection and try again. You can keep working on local files.",
        "Comprueba tu conexión y vuelve a intentarlo. Puedes seguir trabajando con tus archivos locales.";
    RetryLater => "GitHub is busy or unreachable. Wait a moment before retrying.",
        "GitHub está ocupado o no responde. Espera un momento antes de reintentar.";
    CheckAccess => "Check the repository and branch names. Confirm that the GitHub App is installed for that repository, or that your token has Contents read and write access.",
        "Comprueba los nombres del repositorio y la rama. Verifica que la aplicación de GitHub esté instalada en ese repositorio o que tu token tenga permiso de lectura y escritura de Contents (Contenido).";
    ChooseBranch => "Choose an existing branch. For an empty repository, use its default branch.",
        "Elige una rama existente. Si el repositorio está vacío, usa la rama predeterminada.";
    ReplaceToken => "GitHub rejected the credential. Sign out and reconnect with a new code or token.",
        "GitHub rechazó la credencial. Cierra sesión y vuelve a conectar con un código o token nuevo.";
    PublicRepoWarning => "This repository is public. Anyone could read your notes. Nothing was sent.",
        "Este repositorio es público. Cualquiera podría leer tus notas. No se envió nada.";
    ConfirmPublic => "Upload to public {} anyway", "Subir a {} aunque sea público";
    TooLarge => "{} exceeds the 50 MiB sync limit. Keep it local, move it out of the vault, or exclude it in .syncignore.",
        "{} supera el límite de 50 MiB. Consérvalo en local, muévelo fuera de la bóveda o exclúyelo en .syncignore.";
    MissingRemote => "{}: the remote version could not be read. Both versions are unchanged. Try syncing again.",
        "{}: no se pudo leer la versión remota. Ambas versiones se mantienen sin cambios. Vuelve a sincronizar.";
    PathCollision => "{} conflicts with another path. Rename the conflicting file or folder before syncing again.",
        "{} coincide con otra ruta. Cambia el nombre del archivo o carpeta en conflicto antes de volver a sincronizar.";
    CopyIgnored => "{}: .syncignore blocks the conflict copy. Adjust .syncignore and sync again.",
        "{}: .syncignore excluye la copia en conflicto. Ajusta .syncignore y vuelve a sincronizar.";
    IncompleteSnapshot => "{} was left alone because the local or remote file listing was incomplete. Try syncing again.",
        "{} no cambió porque la lista de archivos local o remota estaba incompleta. Vuelve a sincronizar.";
    PatInput => "Personal access token", "Token de acceso personal";
    PatButton => "Sign in with token", "Iniciar sesión con un token";
    PatRequired => "Enter a GitHub token.", "Introduce un token de GitHub.";
    AutoSync => "Automatic sync", "Sincronización automática";
    ConflictDiff => "Changes", "Cambios";
    ConflictCopies => "Conflict copies", "Copias en conflicto";
    ConflictLoading => "Reading both versions", "Leyendo ambas versiones";
    Or => "or", "o";
    KeepCurrent => "Keep current", "Conservar actual";
    UseCopy => "Use copy", "Usar copia";
    InvalidConflictCopy => "This is not a conflict copy.", "Este archivo no es una copia de conflicto.";
    StatusDisconnected => "Not connected", "Sin conectar";
    StatusReady => "Ready to sync", "Lista para sincronizar";
    StatusAttention => "See sync details", "Ver detalles de sincronización";
    History => "History", "Historial";
    NoteHistory => "Note history", "Historial de la nota";
    Back => "Back", "Volver";
    HistoryNeedsLink => "Connect this vault to GitHub before opening its history.",
        "Conecta esta bóveda a GitHub antes de abrir su historial.";
    HistoryNeedsNote => "Open a note to see its history.",
        "Abre una nota para ver su historial.";
    HistoryLoading => "Reading the note's history", "Leyendo el historial de la nota";
    HistoryEmpty => "No commits touch this note yet.",
        "Ningún commit afecta a esta nota todavía.";
    HistoryFailed => "Could not read the note's history",
        "No se pudo leer el historial de la nota";
    VersionLoading => "Reading this version", "Leyendo esta versión";
    VersionNotText => "This version is not valid text, so it cannot be shown.",
        "Esta versión no es texto válido, así que no se puede mostrar.";
    VersionUnavailable => "Could not read this version", "No se pudo leer esta versión";
    VersionMatches => "This version matches the note.", "Esta versión coincide con la nota.";
    AddedLines => "{} added", "{} añadidas";
    RemovedLines => "{} removed", "{} eliminadas";
    RestoreThisVersion => "Restore this version", "Restaurar esta versión";
    Restoring => "Restoring", "Restaurando";
    RestoreKeepsTrash => "The current file is kept in the vault's trash.",
        "El archivo actual se guarda en la papelera de la bóveda.";
    RestoreNeedsNote => "Open the note before restoring a version.",
        "Abre la nota antes de restaurar una versión.";
    RestoreOtherNote => "The open note is not the one this history belongs to.",
        "La nota abierta no es la de este historial.";
    RestoreUnsaved => "Save or discard the open changes before restoring a version.",
        "Guarda o descarta los cambios abiertos antes de restaurar una versión.";
    RestoreChanged => "The note changed on disk, so nothing was restored.",
        "La nota cambió en el disco, así que no se restauró nada.";
    RestoreFailed => "Could not restore this version", "No se pudo restaurar esta versión";
    RestoredFrom => "Restored from {}", "Restaurada desde {}";
    ScopeTitle => "Pairing scope", "Alcance del emparejamiento";
    ScopeChecking => "Checking the token scope", "Comprobando el alcance del token";
    ScopeUnknown => "The token scope was not checked", "No se comprobó el alcance del token";
    ScopeSafe => "Fine-grained token with write access here. Safe to pair once you confirm it is scoped to this repository.",
        "Token de grano fino con escritura aquí. Seguro para emparejar cuando confirmes que está limitado a este repositorio.";
    ScopeMissingWrite => "This token can read the repository but cannot push, so a sync cannot save.",
        "Este token puede leer el repositorio pero no subir cambios, así que la sincronización no puede guardar.";
    ScopePublic => "This repository is public; anyone can read these notes. Pairing is not allowed.",
        "Este repositorio es público; cualquiera puede leer estas notas. No se permite el emparejamiento.";
    ScopeFailed => "Could not check the token scope", "No se pudo comprobar el alcance del token";
    PairBrowser => "Pair browser", "Emparejar navegador";
    PairTitle => "Pair a browser", "Empareja un navegador";
    PairWebUrl => "Web address", "Dirección web";
    PairWarning => "Scan with your phone. Never share or screenshot this QR code.",
        "Escanea con tu teléfono. Nunca compartas ni captures este código QR.";
    PairRequiresSafeScope => "Pairing needs a fine-grained token limited to this repository.",
        "El emparejamiento requiere un token de grano fino limitado a este repositorio.";
    PairInvalidUrl => "Enter an https address, or http://localhost for a local build.",
        "Introduce una dirección https, o http://localhost para una compilación local.";
    PairCodeFailed => "Could not build the pairing code.",
        "No se pudo crear el código de emparejamiento.";
    CreateBranch => "Create branch", "Crear rama";
    CreatingBranch => "Creating branch", "Creando la rama";
    BranchCreated => "Created branch {}", "Se creó la rama {}";
    BranchFailed => "Could not create the branch", "No se pudo crear la rama";
    BranchExists => "That branch already exists.", "Esa rama ya existe.";
    BranchEmpty => "The repository has no commits yet; run a sync first to seed it.",
        "El repositorio aún no tiene commits; ejecuta una sincronización primero.";
    SelectVersion => "Show version {}", "Ver la versión {}";
    OAuthSignIn => "Sign in with GitHub", "Iniciar sesión con GitHub";
    OAuthSignInHelp => "Approve Margen in your browser, then pick one of your private repositories. No code or token to copy.",
        "Autoriza Margen en el navegador y elige uno de tus repositorios privados. Sin códigos ni tokens que copiar.";
    OAuthOpenFromGitHub => "Open from GitHub", "Abrir desde GitHub";
    OAuthOpenFromGitHubHelp => "Setting up another computer? Download a vault you already sync into a folder here.",
        "¿Configuras otro ordenador? Descarga en una carpeta una bóveda que ya sincronizas.";
    OAuthFallbackShow => "Use a fine-grained token or device code instead", "Usar un token de grano fino o un código de dispositivo";
    OAuthFallbackHide => "Hide token and device code options", "Ocultar las opciones de token y código";
    OAuthFallbackHelp => "A fine-grained token can be limited to one repository, and only such a token can pair a browser by QR code.",
        "Un token de grano fino puede limitarse a un solo repositorio, y solo ese token puede emparejar un navegador con código QR.";
    ConsentTitle => "Before you continue", "Antes de continuar";
    ConsentScope => "GitHub asks you to approve the repo scope. It lets Margen read and write every private repository your account can reach.",
        "GitHub te pedirá aprobar el alcance repo. Permite a Margen leer y escribir en todos los repositorios privados a los que accede tu cuenta.";
    ConsentOneRepo => "Margen only syncs the one repository you choose for this vault.",
        "Margen solo sincroniza el repositorio que elijas para esta bóveda.";
    ConsentKeyring => "The sign-in is kept in the system credential store, never in the vault's .app/local/github.toml.",
        "La sesión se guarda en el almacén de credenciales del sistema, nunca en .app/local/github.toml de la bóveda.";
    ConsentRemoteFirst => "After signing in, choose the repository and a folder on this computer to download it into.",
        "Después de iniciar sesión, elige el repositorio y una carpeta de este ordenador donde descargarlo.";
    ContinueInBrowser => "Continue in browser", "Continuar en el navegador";
    UseTokenInstead => "Use a fine-grained token instead", "Usar un token de grano fino";
    OAuthWaiting => "Finish signing in in your browser…", "Termina de iniciar sesión en el navegador…";
    OAuthWaitingHelp => "Approve Margen on GitHub, then come back. Margen continues on its own.",
        "Autoriza Margen en GitHub y vuelve. Margen continúa por su cuenta.";
    ReopenBrowser => "Reopen browser", "Volver a abrir el navegador";
    OAuthFailedTitle => "Sign-in did not finish", "No se completó el inicio de sesión";
    OAuthDeclined => "You declined access on GitHub. Nothing changed in this vault.",
        "Rechazaste el acceso en GitHub. No cambió nada en esta bóveda.";
    OAuthExpired => "The sign-in expired before it finished. Start again to get a fresh one.",
        "El inicio de sesión caducó antes de terminar. Vuelve a empezar para obtener uno nuevo.";
    OAuthRemote => "Could not reach GitHub or the Margen sign-in service. Check the connection and try again.",
        "No se pudo contactar con GitHub ni con el servicio de inicio de sesión de Margen. Revisa la conexión y vuelve a intentarlo.";
    OAuthKeyring => "The system credential store could not keep the sign-in.",
        "El almacén de credenciales del sistema no pudo guardar la sesión.";
    OAuthLocal => "Margen could not finish the link.", "Margen no pudo completar el enlace.";
    OAuthRuleset => "A GitHub ruleset blocks updates to this branch. Choose another branch or ask a repository admin to allow the push.",
        "Una regla de GitHub bloquea los cambios en esta rama. Elige otra rama o pide a un administrador del repositorio que permita el envío.";
    OAuthOrgRestricted => "This organization restricts OAuth apps. An organization owner must approve Margen before it can reach these repositories.",
        "Esta organización restringe las aplicaciones OAuth. Un propietario de la organización debe aprobar Margen antes de que acceda a estos repositorios.";
    OAuthTargetBlocked => "This vault has edits that have not synced yet. Review them before changing the GitHub account or repository.",
        "Esta bóveda tiene cambios sin sincronizar. Revísalos antes de cambiar la cuenta o el repositorio de GitHub.";
    TryAgain => "Try again", "Volver a intentarlo";
    SignedInHandle => "Signed in as @{}", "Sesión iniciada como @{}";
    SwitchAccount => "Switch account", "Cambiar de cuenta";
    Refresh => "Refresh", "Actualizar";
    LoadingRepos => "Loading your private repositories…", "Cargando tus repositorios privados…";
    PickRepo => "Choose a private repository", "Elige un repositorio privado";
    PickRepoHelp => "This vault syncs with the repository you pick. Only private repositories are listed.",
        "Esta bóveda se sincroniza con el repositorio que elijas. Solo aparecen repositorios privados.";
    SearchRepos => "Search repositories", "Buscar repositorios";
    NoRepos => "No private repositories yet. Create one below.", "Aún no hay repositorios privados. Crea uno abajo.";
    NoReposMatch => "No repository matches “{}”.", "Ningún repositorio coincide con «{}».";
    ReadOnly => "Read-only", "Solo lectura";
    ReadOnlyRepo => "{}, read-only: your account cannot push", "{}, solo lectura: tu cuenta no puede enviar cambios";
    SkippedPublic => "{} public", "{} públicos";
    SkippedArchived => "{} archived", "{} archivados";
    SkippedRepos => "Not listed: {}.", "No se muestran: {}.";
    OrgRestrictedNote => "Some organization repositories may need an organization admin to approve the OAuth app.",
        "Algunos repositorios de organizaciones pueden requerir que un administrador apruebe la aplicación OAuth.";
    NewPrivateRepo => "New private repository…", "Nuevo repositorio privado…";
    CreateRepoHelp => "Margen creates it only when you press Create. It is always private.",
        "Margen solo lo crea cuando pulsas Crear. Siempre será privado.";
    RepoName => "Name", "Nombre";
    RepoDescription => "Description", "Descripción";
    Optional => "Optional", "Opcional";
    CreatePrivateRepo => "Create private repository", "Crear repositorio privado";
    CreatingRepo => "Creating the private repository…", "Creando el repositorio privado…";
    Advanced => "Advanced", "Avanzado";
    AdvancedHelp => "Margen uses the default branch, {}. Change it only if this vault syncs another branch.",
        "Margen usa la rama predeterminada, {}. Cámbiala solo si esta bóveda sincroniza otra rama.";
    ReviewTitle => "Review the link", "Revisa el enlace";
    GitHubAccount => "GitHub account", "Cuenta de GitHub";
    PrivateRepoName => "{} (private)", "{} (privado)";
    LocalVault => "Local vault", "Bóveda local";
    DestinationFolder => "Download into", "Descargar en";
    DestinationHelp => "Choose an empty folder on this computer. Margen downloads the repository there and opens it as a vault.",
        "Elige una carpeta vacía de este ordenador. Margen descargará allí el repositorio y lo abrirá como bóveda.";
    FolderPlaceholder => "/path/to/folder", "/ruta/a/la/carpeta";
    BrowseFolder => "Browse…", "Examinar…";
    ChooseAnotherRepo => "Choose another repository", "Elegir otro repositorio";
    LinkAndSync => "Link & sync vault", "Enlazar y sincronizar";
    OpenAndSync => "Download & open vault", "Descargar y abrir la bóveda";
    SwitchWarningTitle => "This vault has edits that have not synced", "Esta bóveda tiene cambios sin sincronizar";
    SwitchWarning => "Margen will not silently send them to a different repository or account. Cancel to sync them to the current target first, or confirm to change the link.",
        "Margen no los enviará en silencio a otro repositorio ni a otra cuenta. Cancela para sincronizarlos primero con el destino actual, o confirma para cambiar el enlace.";
    ConfirmSwitch => "Change link anyway", "Cambiar el enlace de todos modos";
    LinkingVault => "Linking the vault…", "Enlazando la bóveda…";
    SigningOut => "Signing out…", "Cerrando sesión…";
    KeyringNote => "Stored in OS credential store", "Guardado en el llavero del sistema";
    ReconnectBanner => "GitHub authorization expired or was revoked. Your local notes and pending edits are untouched.",
        "La autorización de GitHub caducó o se revocó. Tus notas locales y cambios pendientes siguen intactos.";
    Reconnect => "Reconnect", "Reconectar";
    ChangeRepo => "Change repository", "Cambiar de repositorio";
    SignOutRevoke => "Sign out & revoke GitHub access", "Cerrar sesión y revocar el acceso a GitHub";
    SignOutHelp => "Sign out forgets the sign-in on this computer. Revoking also removes Margen's GitHub access on every device.",
        "Cerrar sesión olvida la sesión en este ordenador. Revocar también retira el acceso de Margen a GitHub en todos los dispositivos.";
    OAuthPairNote => "Accounts signed in with GitHub do not pair by QR code. On Margen Web, choose Sign in with GitHub. QR pairing stays available for fine-grained single-repository tokens.",
        "Las cuentas que inician sesión con GitHub no se emparejan con código QR. En Margen Web, elige Iniciar sesión con GitHub. El emparejamiento QR sigue disponible para tokens de grano fino de un solo repositorio.";
}

/// The text of `key` in the active language.
pub fn label(key: Label) -> &'static str {
    key.text()
}

/// The text of a label with its `{}` replaced by `value`.
pub fn fill(key: Label, value: &str) -> String {
    key.text().replacen("{}", value, 1)
}

pub fn progress(step: Progress) -> String {
    let counts = |key: Label, completed: usize, total: usize| {
        key.text()
            .replace("{done}", &completed.to_string())
            .replace("{total}", &total.to_string())
    };
    match step {
        Progress::ReadingVault => Label::ReadVault.text().into(),
        Progress::CheckingGitHub => Label::CheckGitHub.text().into(),
        Progress::Comparing => Label::Compare.text().into(),
        Progress::Uploading { completed, total } => counts(Label::UploadingCount, completed, total),
        Progress::Publishing => Label::Publish.text().into(),
        Progress::Downloading { completed, total } => {
            counts(Label::DownloadingCount, completed, total)
        }
        Progress::Saving => Label::Finalize.text().into(),
    }
}

fn counts(items: &[(usize, Label, Label)]) -> Vec<String> {
    items
        .iter()
        .filter_map(|&(count, singular, plural)| match count {
            0 => None,
            1 => Some(singular.text().to_owned()),
            _ => Some(fill(plural, &count.to_string())),
        })
        .collect()
}

pub fn pending(pending: &Pending) -> String {
    match pending {
        Pending::Unknown => Label::PendingUnknown.text().into(),
        Pending::Counting => Label::PendingCounting.text().into(),
        Pending::Failed => Label::PendingFailed.text().into(),
        Pending::Known(changes) if changes.total() == 0 => Label::NoPending.text().into(),
        Pending::Known(changes) => {
            let total = fill(Label::PendingCount, &changes.total().to_string());
            let parts = counts(&[
                (changes.added, Label::OneNew, Label::NewCount),
                (changes.modified, Label::OneEdited, Label::EditedCount),
                (changes.deleted, Label::OneDeleted, Label::DeletedCount),
            ]);
            format!("{total}: {}", parts.join(", "))
        }
    }
}

pub fn summary(summary: &SyncSummary) -> String {
    if summary.is_quiet() && summary.copies.is_empty() && summary.warnings.is_empty() {
        return Label::UpToDate.text().into();
    }
    let mut parts = counts(&[
        (summary.uploaded, Label::OneSent, Label::SentCount),
        (summary.downloaded, Label::OneReceived, Label::ReceivedCount),
        (
            summary.deleted_locally + summary.deleted_remotely,
            Label::OneRemoved,
            Label::RemovedCount,
        ),
    ]);
    match summary.copies.len() {
        0 => {}
        1 => parts.push(Label::OneCopy.text().into()),
        count => parts.push(fill(Label::CopyCount, &count.to_string())),
    }
    if !summary.warnings.is_empty() {
        parts.push(Label::NotAllApplied.text().into());
    }
    parts.join(" · ")
}

pub fn relative_time(then: u64, now: u64) -> String {
    let age = |count: u64, singular: Label, plural: Label| {
        if count == 1 {
            singular.text().into()
        } else {
            fill(plural, &count.to_string())
        }
    };
    let elapsed = now.saturating_sub(then);
    match elapsed {
        0..=59 => Label::JustNow.text().into(),
        60..=5_399 => age(elapsed / 60, Label::MinuteAgo, Label::MinutesAgo),
        5_400..=129_599 => age(elapsed / 3_600, Label::HourAgo, Label::HoursAgo),
        129_600..=2_591_999 => age(elapsed / 86_400, Label::DayAgo, Label::DaysAgo),
        _ => super::engine::date_string(then),
    }
}

pub fn warning(warning: &SyncWarning) -> String {
    use core_sync::Warning;
    let (label, path) = match warning {
        SyncWarning::Detail(message) => return message.clone(),
        SyncWarning::Plan(warning) => match warning {
            Warning::FileTooLarge { path, .. } => (Label::TooLarge, path),
            Warning::RemoteContentUnavailable { path } => (Label::MissingRemote, path),
            Warning::PathCollision { path } => (Label::PathCollision, path),
            Warning::ConflictCopyIgnored { path } => (Label::CopyIgnored, path),
            Warning::IncompleteSnapshot { path } => (Label::IncompleteSnapshot, path),
        },
    };
    fill(label, path.as_str())
}

/// The status bar's short sync state, such as "Synced" or "2 pending".
pub fn status(status: SyncStatus) -> String {
    use crate::i18n::{Msg, fill as fill_msg, t};
    match status {
        SyncStatus::Disconnected => label(Label::StatusDisconnected).to_owned(),
        SyncStatus::Ready => Label::StatusReady.text().to_owned(),
        SyncStatus::Attention => Label::StatusAttention.text().to_owned(),
        SyncStatus::Synced => t(Msg::SyncStatusSynced).to_owned(),
        SyncStatus::Pending(count) => fill_msg(Msg::SyncStatusPending, &count.to_string()),
        SyncStatus::Syncing => t(Msg::SyncStatusSyncing).to_owned(),
        SyncStatus::Conflict(count) => fill_msg(
            if count == 1 {
                Msg::SyncStatusConflict
            } else {
                Msg::SyncStatusConflicts
            },
            &count.to_string(),
        ),
        SyncStatus::Offline => t(Msg::SyncStatusOffline).to_owned(),
        SyncStatus::Error => t(Msg::SyncStatusError).to_owned(),
    }
}

/// The accessible name of one history row.
pub fn show_version(sha: &str) -> String {
    fill(Label::SelectVersion, sha)
}

/// The changed-line counts above a diff.
pub fn diff_counts(added: usize, removed: usize) -> String {
    format!(
        "{}  {}",
        fill(Label::AddedLines, &added.to_string()),
        fill(Label::RemovedLines, &removed.to_string())
    )
}

/// The scope check result, in one line.
pub fn scope(report: &PairingScopeReport) -> String {
    match report {
        PairingScopeReport::SafeSingleRepo => label(Label::ScopeSafe).to_owned(),
        PairingScopeReport::BroadClassicScopes(scopes) => {
            let scopes = scopes.join(", ");
            match lang() {
                Lang::En => format!(
                    "Classic scopes reach other repositories ({scopes}). Sync works here; do not pair it with the browser."
                ),
                Lang::Es => format!(
                    "Los alcances clásicos llegan a otros repositorios ({scopes}). La sincronización funciona aquí; no lo emparejes con el navegador."
                ),
            }
        }
        PairingScopeReport::MissingWritePermission => label(Label::ScopeMissingWrite).to_owned(),
        PairingScopeReport::PublicRepository => label(Label::ScopePublic).to_owned(),
    }
}

/// A failed scope check with its redacted detail.
pub fn scope_failure(detail: &str) -> String {
    format!("{}: {detail}", label(Label::ScopeFailed))
}

/// The label of the branch-creation action for `branch`, when it names one.
pub fn create_branch(branch: &str) -> String {
    if branch.is_empty() {
        return label(Label::CreateBranch).to_owned();
    }
    format!("{} \"{branch}\"", label(Label::CreateBranch))
}

/// The label of the branch-creation action while its request runs.
pub fn creating_branch(branch: &str) -> String {
    if branch.is_empty() {
        return label(Label::CreatingBranch).to_owned();
    }
    format!("{} \"{branch}\"", label(Label::CreatingBranch))
}

/// The notice after a branch is created.
pub fn branch_created(branch: &str) -> String {
    fill(Label::BranchCreated, branch)
}

/// A branch-creation failure.
pub fn branch_error(error: &BranchError) -> String {
    match error {
        BranchError::Exists => label(Label::BranchExists).to_owned(),
        BranchError::Empty => label(Label::BranchEmpty).to_owned(),
        BranchError::Remote(detail) => format!("{}: {detail}", label(Label::BranchFailed)),
    }
}

/// A version-read failure.
pub fn version_error(error: &VersionError) -> String {
    match error {
        VersionError::NotText => label(Label::VersionNotText).to_owned(),
        VersionError::Blocked(detail) => detail.clone(),
        VersionError::Remote(detail) => {
            format!("{}: {detail}", label(Label::VersionUnavailable))
        }
    }
}

/// A restore failure.
pub fn restore_error(error: &RestoreError) -> String {
    match error {
        RestoreError::Changed => label(Label::RestoreChanged).to_owned(),
        RestoreError::Local(detail) => format!("{}: {detail}", label(Label::RestoreFailed)),
    }
}

/// The notice after a version is written back.
pub fn restored(sha: &str) -> String {
    fill(Label::RestoredFrom, sha)
}

/// A sign-in or link failure in the active language. A remote or local detail follows the
/// localized lead so the person still sees what GitHub or the system said.
pub fn oauth_failure(failure: &OAuthFailure) -> String {
    let with_detail = |lead: Label, detail: &str| {
        if detail.is_empty() {
            lead.text().to_owned()
        } else {
            format!("{} ({detail})", lead.text())
        }
    };
    match failure {
        OAuthFailure::Declined => Label::OAuthDeclined.text().to_owned(),
        OAuthFailure::Expired => Label::OAuthExpired.text().to_owned(),
        OAuthFailure::NeedsReconnect => Label::ReconnectBanner.text().to_owned(),
        OAuthFailure::TargetSwitchBlocked => Label::OAuthTargetBlocked.text().to_owned(),
        OAuthFailure::RulesetBlocked => Label::OAuthRuleset.text().to_owned(),
        OAuthFailure::OrgOAuthRestricted => Label::OAuthOrgRestricted.text().to_owned(),
        OAuthFailure::Keyring(detail) => with_detail(Label::OAuthKeyring, detail),
        OAuthFailure::Remote(detail) => with_detail(Label::OAuthRemote, detail),
        OAuthFailure::Local(detail) => with_detail(Label::OAuthLocal, detail),
    }
}

/// The note under the repository list naming what discovery left out, if anything.
pub fn skipped_repos(public: usize, archived: usize) -> Option<String> {
    let parts: Vec<String> = [
        (public, Label::SkippedPublic),
        (archived, Label::SkippedArchived),
    ]
    .into_iter()
    .filter(|&(count, _)| count > 0)
    .map(|(count, key)| fill(key, &count.to_string()))
    .collect();
    (!parts.is_empty()).then(|| fill(Label::SkippedRepos, &parts.join(" · ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{self, Lang};
    use core_config::Language;

    #[test]
    fn every_label_has_both_languages() {
        for label in Label::ALL {
            assert!(!label.en().is_empty(), "{label:?} has no English text");
            assert!(!label.es().is_empty(), "{label:?} has no Spanish text");
            assert_eq!(
                label.en().matches("{}").count(),
                label.es().matches("{}").count(),
                "{label:?} placeholder count differs"
            );
        }
    }

    #[test]
    fn the_active_language_picks_the_text() {
        i18n::set(Language::En);
        assert_eq!(label(Label::History), "History");
        i18n::set(Language::Es);
        assert_eq!(label(Label::History), "Historial");
        assert_eq!(lang(), Lang::Es);
        i18n::set(Language::En);
    }

    #[test]
    fn scope_variants_read_differently_and_name_no_credential() {
        let safe = scope(&PairingScopeReport::SafeSingleRepo);
        let broad = scope(&PairingScopeReport::BroadClassicScopes(vec![
            "repo".to_owned(),
            "workflow".to_owned(),
        ]));
        let write = scope(&PairingScopeReport::MissingWritePermission);
        let public = scope(&PairingScopeReport::PublicRepository);
        assert_ne!(safe, broad);
        assert_ne!(safe, write);
        assert_ne!(safe, public);
        assert!(broad.contains("repo, workflow"), "{broad}");
        for text in [safe, broad, write, public] {
            assert!(!text.contains("gho_"), "{text}");
        }

        i18n::set(Language::Es);
        let safe = scope(&PairingScopeReport::SafeSingleRepo);
        let broad = scope(&PairingScopeReport::BroadClassicScopes(vec![
            "repo".to_owned(),
        ]));
        assert!(safe.contains("Seguro"), "{safe}");
        assert!(broad.contains("alcances clásicos"), "{broad}");
        i18n::set(Language::En);
    }

    #[test]
    fn app_failures_keep_their_own_words_and_remote_ones_carry_a_detail() {
        assert_eq!(
            version_error(&VersionError::NotText),
            label(Label::VersionNotText)
        );
        assert_eq!(
            restore_error(&RestoreError::Changed),
            label(Label::RestoreChanged)
        );
        assert_eq!(
            branch_error(&BranchError::Exists),
            label(Label::BranchExists)
        );
        assert!(
            branch_error(&BranchError::Remote("403".to_owned()))
                .contains(label(Label::BranchFailed))
        );
    }
}
