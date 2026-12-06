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

pub fn append_audit_entry(vault_root: &Path, entry: &AuditEntry) -> Result<(), String> {
    let error = || "Could not append to the local AI audit log".to_owned();
    let line = entry.to_jsonl_line().map_err(|_| error())?;
    let mut dir = vault_root.to_path_buf();
    // Do not follow a redirected local directory into a synced part of the vault.
    for name in [".app", "local"] {
        dir.push(name);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(error()),
        }
        if !fs::symlink_metadata(&dir).is_ok_and(|metadata| metadata.is_dir()) {
            return Err(error());
        }
    }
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
