//! Device-local AI chat sessions in `<vault>/.app/local/ai-sessions/`.
//!
//! The folder lives under `.app/local`, which sync never uploads. Each session is one JSON file
//! named after its sanitized ID, written atomically with owner-only permissions. Directory
//! creation never follows a symlink, so a redirected folder cannot move chats into a synced
//! part of the vault.
#![cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the panel switches to persisted sessions in Wave 2"
    )
)]

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use core_ai::TokenUsage;
use core_config::{AiMode, AiPedagogy};
use serde::{Deserialize, Serialize};

use super::storage::local_dir;

pub const SESSIONS_DIR: &str = "ai-sessions";
const EXTENSION: &str = "json";
const MAX_ID_LEN: usize = 64;
/// Larger files are treated as corrupt instead of being read into memory.
const MAX_SESSION_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSession {
    pub id: String,
    pub title: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub mode: AiMode,
    pub pedagogy: AiPedagogy,
    pub model: String,
    pub turns: Vec<SavedTurn>,
}

impl SavedSession {
    pub fn meta(&self) -> SessionMeta {
        SessionMeta {
            id: self.id.clone(),
            title: self.title.clone(),
            updated_at: self.updated_at,
            turn_count: self.turns.len(),
            pedagogy: self.pedagogy,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTurn {
    /// The text sent to the model, including attached context.
    pub prompt: String,
    /// The text shown in the user bubble, in the interface language.
    pub display_prompt: String,
    pub context_label: Option<String>,
    pub response: String,
    pub completed: bool,
    pub tool_steps: Vec<SavedToolStep>,
    pub usage: Option<TokenUsage>,
}

// Turns hold note text; keep it out of logs.
impl fmt::Debug for SavedTurn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedTurn")
            .field("prompt_chars", &self.prompt.chars().count())
            .field("response_chars", &self.response.chars().count())
            .field("completed", &self.completed)
            .field("tool_steps", &self.tool_steps)
            .field("usage", &self.usage)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedToolStep {
    pub call_id: String,
    pub name: String,
    pub summary: String,
    pub detail: Option<String>,
    pub is_error: bool,
}

impl fmt::Debug for SavedToolStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedToolStep")
            .field("call_id", &self.call_id)
            .field("name", &self.name)
            .field("is_error", &self.is_error)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    pub updated_at: u64,
    pub turn_count: usize,
    pub pedagogy: AiPedagogy,
}

/// Whether `id` is a safe file stem: 1 to 64 ASCII letters, digits, `_` or `-`.
pub fn is_valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn checked_id(id: &str) -> Result<&str, String> {
    if is_valid_session_id(id) {
        Ok(id)
    } else {
        Err("Invalid AI session ID".into())
    }
}

/// A new session ID such as `s1765000000-1a2b3c4d5e6f`, unique within this process and
/// unlikely to collide across devices.
pub fn generate_session_id(now_unix: u64) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| u64::from(elapsed.subsec_nanos()));
    let mut mixed =
        nanos ^ (u64::from(std::process::id()) << 32) ^ count.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    // SplitMix64 finalizer, so consecutive IDs do not look sequential.
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^= mixed >> 31;
    format!("s{now_unix}-{:012x}", mixed & 0xFFFF_FFFF_FFFF)
}

/// Creates `.app/local/ai-sessions` without following symlinks and returns its path.
pub fn sessions_dir(vault_root: &Path) -> Result<PathBuf, String> {
    local_dir(vault_root, &[SESSIONS_DIR])
        .map_err(|_| "Could not open the AI sessions folder".into())
}

fn session_path(dir: &Path, id: &str) -> Result<PathBuf, String> {
    Ok(dir.join(format!("{}.{EXTENSION}", checked_id(id)?)))
}

fn read_regular_file(path: &Path) -> io::Result<String> {
    let mut open = OpenOptions::new();
    open.read(true);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    let file = open.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_SESSION_BYTES {
        return Err(io::Error::other("not a session file"));
    }
    let mut text = String::new();
    file.take(MAX_SESSION_BYTES).read_to_string(&mut text)?;
    Ok(text)
}

fn parse(text: &str, id: &str) -> Option<SavedSession> {
    serde_json::from_str::<SavedSession>(text)
        .ok()
        .filter(|session| session.id == id)
}

/// Lists saved sessions, newest first. Unreadable or corrupt files are skipped.
pub fn list_sessions(vault_root: &Path) -> Result<Vec<SessionMeta>, String> {
    let dir = sessions_dir(vault_root)?;
    let entries = fs::read_dir(&dir).map_err(|_| "Could not list AI sessions".to_owned())?;
    let mut sessions: Vec<SessionMeta> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some(EXTENSION) {
                return None;
            }
            let id = path.file_stem()?.to_str()?.to_owned();
            if !is_valid_session_id(&id) {
                return None;
            }
            let text = read_regular_file(&path).ok()?;
            parse(&text, &id).map(|session| session.meta())
        })
        .collect();
    sessions.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(sessions)
}

/// Loads one session. Returns `None` when it does not exist or cannot be parsed.
pub fn load_session(vault_root: &Path, id: &str) -> Result<Option<SavedSession>, String> {
    let path = session_path(&sessions_dir(vault_root)?, id)?;
    match read_regular_file(&path) {
        Ok(text) => Ok(parse(&text, id)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Could not read the AI session".into()),
    }
}

/// Writes a session atomically with owner-only permissions.
pub fn save_session(vault_root: &Path, session: &SavedSession) -> Result<(), String> {
    let error = || "Could not save the AI session".to_owned();
    let dir = sessions_dir(vault_root)?;
    let path = session_path(&dir, &session.id)?;
    let text = serde_json::to_string_pretty(session).map_err(|_| error())?;
    let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| error())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| error())?;
    }
    file.write_all(text.as_bytes()).map_err(|_| error())?;
    file.as_file().sync_all().map_err(|_| error())?;
    // Renaming replaces a symlink at the target instead of writing through it.
    file.persist(&path).map_err(|_| error())?;
    Ok(())
}

/// Deletes one session. A missing session is not an error.
pub fn delete_session(vault_root: &Path, id: &str) -> Result<(), String> {
    let path = session_path(&sessions_dir(vault_root)?, id)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Could not delete the AI session".into()),
    }
}

/// Deletes every session file and returns how many were removed. Other files are left alone.
pub fn clear_all_sessions(vault_root: &Path) -> Result<usize, String> {
    let error = || "Could not clear AI sessions".to_owned();
    let dir = sessions_dir(vault_root)?;
    let mut removed = 0;
    for entry in fs::read_dir(&dir).map_err(|_| error())? {
        let entry = entry.map_err(|_| error())?;
        let path = entry.path();
        let is_session = entry
            .file_type()
            .is_ok_and(|kind| kind.is_file() || kind.is_symlink())
            && path.extension().and_then(|ext| ext.to_str()) == Some(EXTENSION)
            && path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(is_valid_session_id);
        if !is_session {
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => removed += 1,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(error()),
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, updated_at: u64) -> SavedSession {
        SavedSession {
            id: id.into(),
            title: format!("Chat {id}"),
            created_at: 1,
            updated_at,
            mode: AiMode::Agent,
            pedagogy: AiPedagogy::Feynman,
            model: "model".into(),
            turns: vec![SavedTurn {
                prompt: "<context>…</context>\n\nExplain".into(),
                display_prompt: "Explicar".into(),
                context_label: Some("Bio/Cell.md".into()),
                response: "**Answer**".into(),
                completed: true,
                tool_steps: vec![SavedToolStep {
                    call_id: "call_1".into(),
                    name: "read_note".into(),
                    summary: "Read Bio/Cell.md".into(),
                    detail: None,
                    is_error: false,
                }],
                usage: Some(TokenUsage {
                    input_tokens: 10,
                    output_tokens: 5,
                }),
            }],
        }
    }

    #[test]
    fn sessions_round_trip_privately() {
        let vault = tempfile::tempdir().unwrap();
        let saved = session("s1-abc", 5);
        save_session(vault.path(), &saved).unwrap();
        assert_eq!(
            load_session(vault.path(), "s1-abc").unwrap(),
            Some(saved.clone())
        );
        assert_eq!(load_session(vault.path(), "missing").unwrap(), None);
        let path = vault.path().join(".app/local/ai-sessions/s1-abc.json");
        assert!(path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        // Overwrites in place.
        let mut updated = saved;
        updated.title = "Renamed".into();
        save_session(vault.path(), &updated).unwrap();
        assert_eq!(
            load_session(vault.path(), "s1-abc").unwrap().unwrap().title,
            "Renamed"
        );
        assert!(!format!("{updated:?}").contains("Explain"));
    }

    #[test]
    fn listing_is_newest_first_and_skips_corrupt_files() {
        let vault = tempfile::tempdir().unwrap();
        save_session(vault.path(), &session("old", 10)).unwrap();
        save_session(vault.path(), &session("new", 30)).unwrap();
        save_session(vault.path(), &session("mid", 20)).unwrap();
        let dir = sessions_dir(vault.path()).unwrap();
        fs::write(dir.join("broken.json"), "{ not json").unwrap();
        fs::write(dir.join("notes.txt"), "ignored").unwrap();
        // A file whose stored ID does not match its name is ignored.
        let mut renamed = session("other", 99);
        renamed.id = "other".into();
        fs::write(
            dir.join("moved.json"),
            serde_json::to_string(&renamed).unwrap(),
        )
        .unwrap();

        let listed = list_sessions(vault.path()).unwrap();
        let ids: Vec<_> = listed.iter().map(|meta| meta.id.as_str()).collect();
        assert_eq!(ids, ["new", "mid", "old"]);
        assert_eq!(listed[0].turn_count, 1);
        assert_eq!(listed[0].pedagogy, AiPedagogy::Feynman);
        assert_eq!(load_session(vault.path(), "broken").unwrap(), None);
    }

    #[test]
    fn traversal_and_unsafe_ids_are_rejected() {
        let vault = tempfile::tempdir().unwrap();
        let long = "x".repeat(65);
        for id in ["../evil", "a/b", "", "a.b", "..", "ñ", long.as_str()] {
            assert!(!is_valid_session_id(id), "{id:?}");
            let mut bad = session("ok", 1);
            bad.id = id.to_owned();
            assert!(save_session(vault.path(), &bad).is_err());
            assert!(load_session(vault.path(), id).is_err());
            assert!(delete_session(vault.path(), id).is_err());
        }
        assert!(!vault.path().join(".app/local/evil.json").exists());
        assert!(!vault.path().join("evil.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_sessions_folder_is_refused() {
        let vault = tempfile::tempdir().unwrap();
        let synced = tempfile::tempdir().unwrap();
        fs::create_dir_all(vault.path().join(".app/local")).unwrap();
        std::os::unix::fs::symlink(synced.path(), vault.path().join(".app/local/ai-sessions"))
            .unwrap();
        assert!(save_session(vault.path(), &session("s", 1)).is_err());
        assert!(list_sessions(vault.path()).is_err());
        assert_eq!(fs::read_dir(synced.path()).unwrap().count(), 0);
    }

    #[test]
    fn delete_and_clear_all_remove_only_sessions() {
        let vault = tempfile::tempdir().unwrap();
        for (id, at) in [("a", 1), ("b", 2), ("c", 3)] {
            save_session(vault.path(), &session(id, at)).unwrap();
        }
        delete_session(vault.path(), "a").unwrap();
        delete_session(vault.path(), "a").unwrap();
        let dir = sessions_dir(vault.path()).unwrap();
        fs::write(dir.join("keep.txt"), "x").unwrap();
        assert_eq!(clear_all_sessions(vault.path()).unwrap(), 2);
        assert!(list_sessions(vault.path()).unwrap().is_empty());
        assert!(dir.join("keep.txt").exists());
        assert_eq!(clear_all_sessions(vault.path()).unwrap(), 0);
    }

    #[test]
    fn generated_ids_are_valid_and_distinct() {
        let ids: Vec<_> = (0..64)
            .map(|_| generate_session_id(1_765_000_000))
            .collect();
        assert!(ids.iter().all(|id| is_valid_session_id(id)));
        assert!(ids[0].starts_with("s1765000000-"));
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn older_files_with_missing_fields_still_load() {
        let vault = tempfile::tempdir().unwrap();
        let dir = sessions_dir(vault.path()).unwrap();
        fs::write(
            dir.join("legacy.json"),
            r#"{"id":"legacy","title":"T","turns":[{"prompt":"p","response":"r"}]}"#,
        )
        .unwrap();
        let loaded = load_session(vault.path(), "legacy").unwrap().unwrap();
        assert_eq!(loaded.turns[0].response, "r");
        assert_eq!(loaded.pedagogy, AiPedagogy::Standard);
    }
}
