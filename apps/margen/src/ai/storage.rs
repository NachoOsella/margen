use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use core_ai::AuditEntry;
use core_config::{AI_CREDENTIAL_FILENAME, AiCredential};

const AUDIT_FILENAME: &str = "ai-log.jsonl";
const HOST_FILENAME: &str = "ai-host-id";

pub fn default_credential_path() -> Option<PathBuf> {
    crate::device::default_path().map(|path| path.with_file_name(AI_CREDENTIAL_FILENAME))
}

pub fn load_credential(path: &Path) -> Result<Option<AiCredential>, String> {
    match fs::read_to_string(path) {
        Ok(source) => AiCredential::parse(&source)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Could not read AI credentials".into()),
    }
}

fn write_temp(path: &Path, bytes: &[u8]) -> io::Result<tempfile::NamedTempFile> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

pub fn save_credential(path: &Path, credential: &AiCredential) -> Result<(), String> {
    let text = credential.to_toml().map_err(|error| error.to_string())?;
    write_temp(path, text.as_bytes())
        .and_then(|file| file.persist(path).map_err(|error| error.error))
        .map_err(|_| "Could not save AI credentials".to_owned())?;
    Ok(())
}

/// Stores or removes the OpenAI API key while keeping any ChatGPT sign-in. A blank key is
/// removed. The file is deleted when nothing else remains in it.
pub fn save_api_key(path: &Path, api_key: Option<String>) -> Result<AiCredential, String> {
    // Error messages never include the key.
    let mut credential = load_credential(path)
        .map_err(|_| "Could not read AI credentials".to_owned())?
        .unwrap_or_default();
    credential.api_key = api_key
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty());
    if credential.api_key.is_none() && is_empty_credential(&credential) {
        delete_credential(path)?;
    } else {
        save_credential(path, &credential)
            .map_err(|_| "Could not save the AI API key".to_owned())?;
    }
    Ok(credential)
}

/// Signs out of ChatGPT: removes the OAuth tokens and account labels, keeps an API key, and
/// deletes the file when no API key remains.
pub fn clear_oauth_tokens(path: &Path) -> Result<(), String> {
    let Some(mut credential) =
        load_credential(path).map_err(|_| "Could not read AI credentials".to_owned())?
    else {
        return Ok(());
    };
    if !credential.has_api_key() {
        return delete_credential(path);
    }
    credential.access_token.clear();
    credential.refresh_token = None;
    credential.expires_at = None;
    credential.account_email = None;
    credential.account_name = None;
    credential.scopes.clear();
    save_credential(path, &credential)
}

/// Whether the credential holds neither OAuth tokens nor an API key.
fn is_empty_credential(credential: &AiCredential) -> bool {
    !credential.is_connected() && credential.refresh_token.is_none() && !credential.has_api_key()
}

pub fn delete_credential(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Could not delete AI credentials".into()),
    }
}

/// Retain a host identity across sign-outs without retaining account credentials.
pub(super) fn load_or_create_host_id(
    path: &Path,
    credential: Option<&AiCredential>,
) -> Result<String, String> {
    let path = path.with_file_name(HOST_FILENAME);
    let error = || "Could not store the AI host identifier".to_owned();
    let read = |value: String| {
        let value = value.trim();
        if value.strip_prefix("urn:uuid:").is_some_and(|id| {
            id.len() == 36
                && id.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
        }) {
            Ok(value.to_owned())
        } else {
            Err(error())
        }
    };
    match fs::read_to_string(&path) {
        Ok(value) => return read(value),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(error()),
    }
    let host_id = match credential.filter(|credential| !credential.host_id.is_empty()) {
        Some(credential) => read(credential.host_id.clone())?,
        None => core_ai::oauth::random_host_id().map_err(|_| error())?,
    };
    let file = write_temp(&path, host_id.as_bytes()).map_err(|_| error())?;
    match file.persist_noclobber(&path) {
        Ok(_) => Ok(host_id),
        Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
            read(fs::read_to_string(&path).map_err(|_| error())?)
        }
        Err(_) => Err(error()),
    }
}

/// Creates `<vault>/.app/local/<names...>` one level at a time without following a symlink,
/// so a redirected local directory cannot leak device-local files into a synced folder.
pub(super) fn local_dir(vault_root: &Path, names: &[&str]) -> io::Result<PathBuf> {
    let mut dir = vault_root.to_path_buf();
    for name in [".app", "local"].iter().chain(names) {
        dir.push(name);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
        if !fs::symlink_metadata(&dir).is_ok_and(|metadata| metadata.is_dir()) {
            return Err(io::Error::other(
                "local AI directory is not a plain directory",
            ));
        }
    }
    Ok(dir)
}

pub fn append_audit_entry(vault_root: &Path, entry: &AuditEntry) -> Result<(), String> {
    let error = || "Could not append to the local AI audit log".to_owned();
    let line = entry.to_jsonl_line().map_err(|_| error())?;
    let dir = local_dir(vault_root, &[]).map_err(|_| error())?;
    let path = dir.join(AUDIT_FILENAME);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        _ => return Err(error()),
    }
    let mut open = OpenOptions::new();
    open.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        open.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    open.open(path)
        .and_then(|mut file| file.write_all(line.as_bytes()))
        .map_err(|_| error())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oauth() -> AiCredential {
        AiCredential {
            host_id: "urn:uuid:host".into(),
            issued_client_id: Some("client".into()),
            access_token: "secret-access".into(),
            refresh_token: Some("secret-refresh".into()),
            expires_at: Some(10),
            account_email: Some("a@example.com".into()),
            account_name: Some("A".into()),
            scopes: vec!["scope".into()],
            ..AiCredential::default()
        }
    }

    #[test]
    fn api_key_is_trimmed_kept_across_sign_out_and_removed_when_blank() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ai-auth.toml");
        save_credential(&path, &oauth()).unwrap();

        let saved = save_api_key(&path, Some("  sk-test-key \n".into())).unwrap();
        assert_eq!(saved.api_key.as_deref(), Some("sk-test-key"));
        assert!(saved.is_connected());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        clear_oauth_tokens(&path).unwrap();
        let left = load_credential(&path).unwrap().unwrap();
        assert!(!left.is_connected());
        assert_eq!(left.refresh_token, None);
        assert_eq!(left.account_email, None);
        assert!(left.scopes.is_empty());
        assert_eq!(left.api_key.as_deref(), Some("sk-test-key"));
        assert_eq!(left.host_id, "urn:uuid:host");

        let cleared = save_api_key(&path, Some("   ".into())).unwrap();
        assert_eq!(cleared.api_key, None);
        assert!(!path.exists());
    }

    #[test]
    fn clearing_oauth_without_an_api_key_deletes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ai-auth.toml");
        clear_oauth_tokens(&path).unwrap();
        save_credential(&path, &oauth()).unwrap();
        clear_oauth_tokens(&path).unwrap();
        assert!(!path.exists());
        save_api_key(&path, None).unwrap();
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn local_dir_refuses_symlinked_folders() {
        let vault = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        fs::create_dir(vault.path().join(".app")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), vault.path().join(".app/local")).unwrap();
        assert!(local_dir(vault.path(), &["ai-sessions"]).is_err());
        assert!(!elsewhere.path().join("ai-sessions").exists());
    }
}
