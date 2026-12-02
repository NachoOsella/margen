//! English and Spanish text for the sync panel's history and connection checks.
//!
//! The catalog in [`crate::i18n`] owns the shell's shared messages; these labels belong to the
//! GitHub panel and are kept here so a new panel string lands with both languages. Every helper
//! reads the active language at call time, and app errors are localized here rather than on a
//! task thread, whose language is always the default.

use core_github::PairingScopeReport;

use super::SyncStatus;
use super::connect::BranchError;
use super::history::{RestoreError, VersionError};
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
}

/// The text of `key` in the active language.
pub fn label(key: Label) -> &'static str {
    key.text()
}

/// The text of a label with its `{}` replaced by `value`.
fn fill(key: Label, value: &str) -> String {
    key.text().replacen("{}", value, 1)
}

/// The status bar's short sync state, such as "Synced" or "2 pending".
pub fn status(status: SyncStatus) -> String {
    use crate::i18n::{Msg, fill as fill_msg, t};
    match status {
        SyncStatus::Disconnected => label(Label::StatusDisconnected).to_owned(),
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
