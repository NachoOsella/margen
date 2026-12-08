//! Local storage for desktop OAuth credentials. There is no plaintext fallback.

use std::fmt;
use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredOAuthSecret {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<u64>,
    pub refresh_expires_at: Option<u64>,
    pub account_id: Option<u64>,
    pub login: Option<String>,
    pub scopes: Vec<String>,
}

impl fmt::Debug for StoredOAuthSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredOAuthSecret")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl StoredOAuthSecret {
    pub fn is_expired(&self, now_unix: u64, leeway_secs: u64) -> bool {
        self.expires_at
            .is_some_and(|expiry| expiry <= now_unix.saturating_add(leeway_secs))
    }
}

pub trait SecretStore: Send + Sync {
    fn load(&self, key: &str) -> Result<Option<StoredOAuthSecret>, String>;
    fn save(&self, key: &str, secret: &StoredOAuthSecret) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
    fn backend_name(&self) -> &'static str;
}

pub struct OsSecretStore;

pub fn credential_ref_for_account(account_id: u64) -> String {
    format!("gh-oauth-{account_id}")
}

impl SecretStore for OsSecretStore {
    fn load(&self, key: &str) -> Result<Option<StoredOAuthSecret>, String> {
        validate_key(key)?;
        platform::load(key)?
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|_| "Invalid OS keyring credential".into())
            })
            .transpose()
    }

    fn save(&self, key: &str, secret: &StoredOAuthSecret) -> Result<(), String> {
        validate_key(key)?;
        let bytes =
            serde_json::to_vec(secret).map_err(|_| "Could not encode OS keyring credential")?;
        platform::save(key, &bytes)
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        validate_key(key)?;
        platform::delete(key)
    }

    fn backend_name(&self) -> &'static str {
        platform::NAME
    }
}

fn validate_key(key: &str) -> Result<(), String> {
    if !key.is_empty()
        && key.len() <= 80
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        Ok(())
    } else {
        Err("Invalid OS keyring reference".into())
    }
}

fn run(command: &mut Command, input: Option<&[u8]>) -> Result<Output, String> {
    let unavailable = || format!("{} is unavailable", platform::NAME);
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| unavailable())?;
    let written = input.map(|bytes| child.stdin.take().expect("piped stdin").write_all(bytes));
    let output = child.wait_with_output().map_err(|_| unavailable())?;
    if written.is_some_and(|result| result.is_err()) {
        return Err(unavailable());
    }
    Ok(output)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;

    pub const NAME: &str = "Linux Secret Service (secret-tool)";
    const SERVICE: &str = "margen-github-oauth";

    fn command(action: &str, key: &str, input: Option<&[u8]>) -> Result<Option<Vec<u8>>, String> {
        let mut cmd = Command::new("secret-tool");
        cmd.arg(action);
        if action == "store" {
            cmd.arg("--label=Margen GitHub OAuth");
        }
        let output = run(cmd.args(["service", SERVICE, "key", key]), input)?;
        if output.status.success() {
            Ok(Some(output.stdout))
        } else if action != "store" && output.status.code() == Some(1) && output.stderr.is_empty() {
            Ok(None)
        } else {
            Err(format!(
                "{NAME} failed; check that the keyring daemon is running and unlocked"
            ))
        }
    }

    pub fn load(key: &str) -> Result<Option<Vec<u8>>, String> {
        command("lookup", key, None)
    }

    pub fn save(key: &str, bytes: &[u8]) -> Result<(), String> {
        command("store", key, Some(bytes)).map(|_| ())
    }

    pub fn delete(key: &str) -> Result<(), String> {
        command("clear", key, None).map(|_| ())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::fmt::Write as _;

    pub const NAME: &str = "macOS Keychain";
    const SERVICE: &str = "app.margen.github-oauth";

    fn command(action: &str, key: &str, args: &[&str]) -> Result<Option<Vec<u8>>, String> {
        let output = run(
            Command::new("/usr/bin/security")
                .args([action, "-s", SERVICE, "-a", key])
                .args(args),
            None,
        )?;
        if output.status.success() {
            Ok(Some(output.stdout))
        } else if output.status.code() == Some(44) {
            Ok(None)
        } else {
            Err(format!("{NAME} operation failed"))
        }
    }

    pub fn load(key: &str) -> Result<Option<Vec<u8>>, String> {
        command("find-generic-password", key, &["-w"])
    }

    pub fn save(key: &str, bytes: &[u8]) -> Result<(), String> {
        // The interactive command reads from stdin. Hex keeps its entire payload one argument.
        let mut line = format!("add-generic-password -U -s {SERVICE} -a {key} -X ");
        for byte in bytes {
            write!(line, "{byte:02x}").expect("writing to a String");
        }
        line.push('\n');
        run(
            Command::new("/usr/bin/security").arg("-i"),
            Some(line.as_bytes()),
        )?;
        // The interactive shell can exit successfully even when its subcommand failed.
        if load(key)?.is_some_and(|actual| actual.strip_suffix(b"\n").unwrap_or(&actual) == bytes) {
            Ok(())
        } else {
            Err(format!("{NAME} could not save the credential"))
        }
    }

    pub fn delete(key: &str) -> Result<(), String> {
        command("delete-generic-password", key, &[]).map(|_| ())
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use std::{fs, path::PathBuf};

    pub const NAME: &str = "Windows DPAPI";

    fn path(key: &str) -> Result<PathBuf, String> {
        let root = std::env::var_os("LOCALAPPDATA")
            .ok_or("Windows credential directory is unavailable")?;
        Ok(PathBuf::from(root)
            .join("Margen")
            .join("credentials")
            .join(format!("{key}.dpapi")))
    }

    fn crypt(method: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let script = format!(
            "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Security; $buffer=New-Object IO.MemoryStream; [Console]::OpenStandardInput().CopyTo($buffer); $result=[Security.Cryptography.ProtectedData]::{method}($buffer.ToArray(), $null, [Security.Cryptography.DataProtectionScope]::CurrentUser); [Console]::OpenStandardOutput().Write($result,0,$result.Length)"
        );
        let output = run(
            Command::new("powershell.exe").args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ]),
            Some(bytes),
        )?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(format!("{NAME} operation failed"))
        }
    }

    pub fn load(key: &str) -> Result<Option<Vec<u8>>, String> {
        match fs::read(path(key)?) {
            Ok(bytes) => crypt("Unprotect", &bytes).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err("Could not read Windows credential".into()),
        }
    }

    pub fn save(key: &str, bytes: &[u8]) -> Result<(), String> {
        let protected = crypt("Protect", bytes)?;
        let path = path(key)?;
        let parent = path.parent().expect("credential directory");
        let failed = |_| "Could not save Windows credential".to_owned();
        fs::create_dir_all(parent).map_err(failed)?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(failed)?;
        file.write_all(&protected).map_err(failed)?;
        file.as_file().sync_all().map_err(failed)?;
        file.persist(path)
            .map_err(|_| "Could not replace Windows credential".to_owned())?;
        Ok(())
    }

    pub fn delete(key: &str) -> Result<(), String> {
        match fs::remove_file(path(key)?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("Could not delete Windows credential".into()),
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod platform {
    pub const NAME: &str = "OS keyring";
    pub fn load(_: &str) -> Result<Option<Vec<u8>>, String> {
        Err("OS keyring is unsupported".into())
    }
    pub fn save(_: &str, _: &[u8]) -> Result<(), String> {
        Err("OS keyring is unsupported".into())
    }
    pub fn delete(_: &str) -> Result<(), String> {
        Err("OS keyring is unsupported".into())
    }
}

#[derive(Default)]
pub struct MemorySecretStore(
    std::sync::Mutex<std::collections::BTreeMap<String, StoredOAuthSecret>>,
);

impl SecretStore for MemorySecretStore {
    fn load(&self, key: &str) -> Result<Option<StoredOAuthSecret>, String> {
        Ok(self
            .0
            .lock()
            .map_err(|_| "Memory keyring is unavailable")?
            .get(key)
            .cloned())
    }

    fn save(&self, key: &str, secret: &StoredOAuthSecret) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|_| "Memory keyring is unavailable")?
            .insert(key.to_owned(), secret.clone());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|_| "Memory keyring is unavailable")?
            .remove(key);
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "Memory keyring"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_round_trip_in_memory_and_debug_is_redacted() {
        let secret = StoredOAuthSecret {
            access_token: "synthetic-access".into(),
            refresh_token: Some("synthetic-refresh".into()),
            expires_at: Some(100),
            refresh_expires_at: None,
            account_id: Some(42),
            login: Some("octocat".into()),
            scopes: vec!["repo".into()],
        };
        let key = credential_ref_for_account(42);
        let store = MemorySecretStore::default();
        assert_eq!(store.load(&key).unwrap(), None);
        let encoded = serde_json::to_vec(&secret).unwrap();
        let decoded = serde_json::from_slice::<StoredOAuthSecret>(&encoded).unwrap();
        store.save(&key, &decoded).unwrap();
        assert_eq!(store.load(&key).unwrap(), Some(secret.clone()));
        assert!(!secret.is_expired(89, 10));
        assert!(secret.is_expired(90, 10));
        let shown = format!("{secret:?}");
        assert!(!shown.contains("synthetic-"));
        store.delete(&key).unwrap();
        assert_eq!(store.load(&key).unwrap(), None);
        let bad_key = "../synthetic-access";
        for error in [
            OsSecretStore.load(bad_key).unwrap_err(),
            OsSecretStore.save(bad_key, &secret).unwrap_err(),
            OsSecretStore.delete(bad_key).unwrap_err(),
        ] {
            assert!(!error.contains("synthetic-"));
        }
    }
}
