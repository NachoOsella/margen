//! One sync session: read the vault, compare it with GitHub, and apply the plan.
//!
//! Everything here is Rune-free and runs on a task thread, never on the UI thread. The session is
//! generic over [`HttpClient`], so tests drive it with a scripted GitHub and the window drives it
//! with `reqwest`.
//!
//! Order of work, as `core-sync` documents it:
//!
//! 1. Verify the remote head the plan was built on. A branch that moved stops the sync before any
//!    local write.
//! 2. Apply local deletions, which free paths a download may need.
//! 3. Write conflict copies, then uploads.
//! 4. Commit the remote side in one non-forced batch.
//! 5. Write downloads.
//! 6. Record the new baselines and cache the base blobs for the next three-way merge.
//! 7. Remove the base blobs the written state no longer references.
//!
//! Every local write and deletion checks the blob the plan expected first, so an edit made
//! between the listing and the write aborts that path instead of losing it. A failed conflict
//! copy cancels the whole remote commit: the original is never replaced without its copy.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use core_config::{GITHUB_CREDENTIAL_PATH, GithubAuthKind, GithubCredential};
use core_github::{Batch, FileChange, GithubClient, GithubError, HttpClient, Repo, Token, Tree};
use core_sync::{
    BlobCache, Change, ChangeKind, MERGEABLE_EXTENSIONS, PlanAction, PlanInput, Side, StateUpdate,
    SyncIgnore, SyncPlan, SyncState, SyncTarget, blob_sha, commit_message, detect_changes,
    plan_changes,
};
use core_vault::{LocalFs, ReplaceOutcome, Storage, VaultPath};

use super::keyring::StoredOAuthSecret;
use super::{ConflictChoice, OAuthFailure};

use crate::vault::block_on;

/// Where the first commit of an empty repository is seeded. It sits in the reserved
/// `.app/local/` tree, so it never comes back as a note on another device.
const SEED_PATH: &str = ".app/local/.keep";

/// `.app/cache/`, reserved by the ignore rules and never synced.
const CACHE_DIR: &str = ".app/cache";

/// What one sync session compares and where it writes.
pub struct Run {
    /// Vault root.
    pub root: std::path::PathBuf,
    /// Repository to sync with.
    pub repo: Repo,
    /// Branch to sync with.
    pub branch: String,
    /// Name shown in the commit message.
    pub device: String,
    /// The clock the session runs at.
    pub now: SystemTime,
}

/// Work in progress. A blob is staged before the ref update accepts the batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    ReadingVault,
    CheckingGitHub,
    Comparing,
    Uploading { completed: usize, total: usize },
    Publishing,
    Downloading { completed: usize, total: usize },
    Saving,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncWarning {
    Plan(core_sync::Warning),
    Detail(String),
}

/// What a finished sync did, for the panel and the last-sync line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncSummary {
    /// Files written locally and pushed.
    pub uploaded: usize,
    /// Files fetched and written locally.
    pub downloaded: usize,
    /// Local files removed because the remote deleted them.
    pub deleted_locally: usize,
    /// Remote paths removed because the local side deleted them.
    pub deleted_remotely: usize,
    /// Conflict copies written, oldest first.
    pub copies: Vec<String>,
    /// Work the plan skipped or could not finish.
    pub warnings: Vec<SyncWarning>,
    /// When the session finished, in seconds since the Unix epoch.
    pub finished_at: u64,
    /// The commit the remote ended on, when it has one.
    pub head: Option<String>,
}

impl SyncSummary {
    /// Whether the session left every file alone.
    pub fn is_quiet(&self) -> bool {
        self.uploaded == 0
            && self.downloaded == 0
            && self.deleted_locally == 0
            && self.deleted_remotely == 0
    }
}

/// Why a session stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncFailure {
    /// A local file could not be read or written.
    Local(String),
    /// GitHub answered with an error.
    Github(String),
    /// The session stopped on purpose to avoid overwriting work.
    Refused(String),
    /// The comparison itself failed, for example on an unreadable sync state.
    Plan(String),
    /// The repository is public and this vault has not confirmed uploading notes to it.
    PublicRepository(String),
}

impl fmt::Display for SyncFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(message) => f.write_str(message),
            Self::Github(message) => write!(f, "GitHub: {message}"),
            Self::Refused(message) => f.write_str(message),
            Self::Plan(message) => write!(f, "could not compare the vault: {message}"),
            Self::PublicRepository(repo) => write!(
                f,
                "{repo} is a public repository, so anyone could read these notes; nothing was sent"
            ),
        }
    }
}

impl From<GithubError> for SyncFailure {
    fn from(error: GithubError) -> Self {
        Self::Github(error.to_string())
    }
}

/// Local changes the panel counts before a sync runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingChanges {
    /// Files that were never synced.
    pub added: usize,
    /// Files whose bytes differ from the last synced blob.
    pub modified: usize,
    /// Files the state knows and the vault no longer has.
    pub deleted: usize,
}

impl PendingChanges {
    /// Total number of local changes.
    pub fn total(&self) -> usize {
        self.added + self.modified + self.deleted
    }
}

/// Compares the local blobs with the state for `target`. Pure: no I/O, no network.
///
/// A state recorded for another repository or branch is not a baseline, so every local file
/// counts as new. That matches what the next sync plans and never reports a deletion it cannot
/// prove.
pub fn count_pending(
    local: &BTreeMap<VaultPath, String>,
    state: &SyncState,
    target: &SyncTarget,
    ignore: &SyncIgnore,
) -> PendingChanges {
    let baseline = state.matches_target(target);
    let mut pending = PendingChanges::default();
    for (path, blob) in local {
        if ignore.is_file_ignored(path) {
            continue;
        }
        if !baseline || state.blob(path).is_none() {
            pending.added += 1;
        } else if state.blob(path) != Some(blob.as_str()) {
            pending.modified += 1;
        }
    }
    if baseline {
        for path in state.paths() {
            if local.contains_key(path) || ignore.is_file_ignored(path) {
                continue;
            }
            pending.deleted += 1;
        }
    }
    pending
}

/// Reverses the dated sibling name produced by `core_sync::conflict_copy_path`.
pub fn original_path_for_conflict(copy_path: &str) -> Option<String> {
    let path = VaultPath::new(copy_path).ok()?;
    let (folder, name) = path
        .as_str()
        .rsplit_once('/')
        .unwrap_or(("", path.as_str()));
    let (stem, extension) = match name.rfind('.') {
        None | Some(0) => (name, ""),
        Some(dot) => name.split_at(dot),
    };
    let (stem, suffix) = stem.strip_suffix(')')?.rsplit_once(" (conflict ")?;
    let (date, index) = suffix
        .split_once(' ')
        .map_or((suffix, None), |(date, index)| (date, Some(index)));
    if date.len() != 10
        || !date.bytes().enumerate().all(|(i, byte)| {
            if i == 4 || i == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
        || index.is_some_and(|index| {
            index.starts_with('0')
                || !index.bytes().all(|b| b.is_ascii_digit())
                || !index.parse::<usize>().is_ok_and(|n| n >= 2)
        })
        || stem.is_empty()
    {
        return None;
    }
    let original = if folder.is_empty() {
        format!("{stem}{extension}")
    } else {
        format!("{folder}/{stem}{extension}")
    };
    VaultPath::new(&original)
        .ok()
        .map(|path| path.as_str().to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictSnapshot {
    pub original: Vec<u8>,
    pub copy: Vec<u8>,
    pub diff: Vec<core_sync::DiffLine>,
}

fn conflict_paths(original: &str, copy: &str) -> Result<(VaultPath, VaultPath), String> {
    if original_path_for_conflict(copy).as_deref() != Some(original) {
        return Err("not a conflict copy for this file".to_owned());
    }
    let path = |path| VaultPath::new(path).map_err(|error| error.to_string());
    Ok((path(original)?, path(copy)?))
}

pub fn load_conflict(root: &Path, original: &str, copy: &str) -> Result<ConflictSnapshot, String> {
    let (original, copy) = conflict_paths(original, copy)?;
    let fs = LocalFs::open(root).map_err(|error| error.to_string())?;
    block_on(async {
        let original = fs
            .read(&original)
            .await
            .map_err(|error| error.to_string())?;
        let copy = fs.read(&copy).await.map_err(|error| error.to_string())?;
        let diff = match (std::str::from_utf8(&original), std::str::from_utf8(&copy)) {
            (Ok(old), Ok(new)) => core_sync::diff_lines(old, new, 3)
                .hunks
                .into_iter()
                .flat_map(|hunk| hunk.lines)
                .collect(),
            _ => Vec::new(),
        };
        Ok(ConflictSnapshot {
            original,
            copy,
            diff,
        })
    })
}

pub fn resolve_conflict(
    root: &Path,
    choice: ConflictChoice,
    original: &str,
    copy: &str,
    expected_original: &[u8],
    copy_bytes: &[u8],
) -> Result<(), String> {
    let (original, copy) = conflict_paths(original, copy)?;
    let fs = LocalFs::open(root).map_err(|error| error.to_string())?;
    block_on(async {
        if fs.read(&copy).await.map_err(|error| error.to_string())? != copy_bytes {
            return Err("the conflict copy changed on disk; reopen it before resolving".to_owned());
        }
        let original_unchanged = match choice {
            ConflictChoice::KeepOriginal => {
                fs.read(&original)
                    .await
                    .map_err(|error| error.to_string())?
                    == expected_original
            }
            ConflictChoice::KeepConflictCopy => {
                fs.replace_if(&original, expected_original, copy_bytes)
                    .await
                    .map_err(|error| error.to_string())?
                    == ReplaceOutcome::Replaced
            }
        };
        if !original_unchanged {
            return Err(
                "the original changed on disk; reopen the conflict before resolving".to_owned(),
            );
        }
        fs.delete(&copy).await.map_err(|error| error.to_string())
    })
}

/// Reads the device's GitHub link. A missing file is an unlinked credential, not an error.
pub fn read_credential(root: &Path) -> Result<GithubCredential, String> {
    let path = std::path::Path::new(root).join(GITHUB_CREDENTIAL_PATH);
    match std::fs::read_to_string(&path) {
        Ok(source) => GithubCredential::parse(&source)
            .map_err(|error| format!("{GITHUB_CREDENTIAL_PATH} cannot be read: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(GithubCredential::default())
        }
        Err(error) => Err(format!("{GITHUB_CREDENTIAL_PATH} cannot be read: {error}")),
    }
}

/// Writes the link, keeping the token readable only by its owner.
pub fn write_credential(root: &Path, credential: &GithubCredential) -> Result<(), String> {
    let text = credential
        .to_toml()
        .map_err(|error| format!("{GITHUB_CREDENTIAL_PATH} cannot be written: {error}"))?;
    let fs = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    let path = VaultPath::new(GITHUB_CREDENTIAL_PATH).expect("the credential path is valid");
    block_on(fs.write_atomic(&path, text.as_bytes()))
        .map_err(|error| format!("{GITHUB_CREDENTIAL_PATH} cannot be written: {error}"))?;
    restrict_to_owner(root)
}

/// Validates a reviewed link without modifying the existing baseline or notes.
pub(super) fn oauth_link(
    root: &Path,
    secret: &StoredOAuthSecret,
    selection: &super::oauth::LinkSelection,
) -> Result<GithubCredential, OAuthFailure> {
    let super::oauth::LinkSelection {
        credential_ref,
        repo,
        branch,
        account,
        allow_target_change,
        remote_first,
    } = selection;
    if secret.account_id != Some(account.id)
        || *credential_ref != super::keyring::credential_ref_for_account(account.id)
    {
        return Err(OAuthFailure::NeedsReconnect);
    }
    let parsed = Repo::parse(&repo.full_name)?;
    if !repo.is_selectable_private() {
        return Err(OAuthFailure::Local(
            "Select an active private repository".into(),
        ));
    }
    check_push_access(&parsed, repo).map_err(|error| OAuthFailure::Local(error.to_string()))?;
    super::parse_target(&repo.full_name, branch).map_err(OAuthFailure::Local)?;

    let previous = read_credential(root).map_err(OAuthFailure::Local)?;
    let fs = LocalFs::open(root).map_err(|error| OAuthFailure::Local(error.to_string()))?;
    let state = read_state(&fs).map_err(|error| OAuthFailure::Local(error.to_string()))?;
    let same_account = previous.account_id.map_or_else(
        || {
            previous
                .login
                .as_deref()
                .is_some_and(|login| login.eq_ignore_ascii_case(&account.login))
        },
        |id| id == account.id,
    );
    let same_target = previous.same_target(&repo.full_name, branch);
    let target = state.target().filter(|target| {
        target.repository.eq_ignore_ascii_case(&repo.full_name) && target.branch == *branch
    });
    let baseline_moves = state.target().is_some() && target.is_none();
    if *remote_first
        || !allow_target_change
            && (baseline_moves || previous.is_linked() && !(same_target && same_account))
    {
        let ignore = read_ignore(&fs).map_err(|error| OAuthFailure::Local(error.to_string()))?;
        let local = collect_local(root, &ignore).map_err(OAuthFailure::Local)?;
        if *remote_first {
            if previous.is_linked()
                || state.target().is_some()
                || !local.complete
                || !local.files.is_empty()
            {
                return Err(OAuthFailure::Local(
                    "Choose a new or empty vault folder".into(),
                ));
            }
        } else {
            let blobs = local
                .files
                .into_iter()
                .map(|(path, bytes)| (path, blob_sha(&bytes)))
                .collect();
            let previous_target =
                SyncTarget::new(previous.repository.clone(), previous.branch.clone());
            let baseline = state.target().unwrap_or(&previous_target);
            if !local.complete || count_pending(&blobs, &state, baseline, &ignore).total() > 0 {
                return Err(OAuthFailure::TargetSwitchBlocked);
            }
        }
    }
    Ok(GithubCredential {
        auth_kind: GithubAuthKind::OAuthKeyring,
        credential_ref: Some(credential_ref.clone()),
        account_id: Some(account.id),
        login: Some(account.login.clone()),
        repository: target.map_or_else(|| parsed.slug(), |target| target.repository.clone()),
        branch: branch.clone(),
        scopes: secret.scopes.clone(),
        last_synced_at: (same_target && same_account && !baseline_moves)
            .then_some(previous.last_synced_at)
            .flatten(),
        token: String::new(),
    })
}

/// Where the repositories this device may upload to although they are public are listed.
pub const PUBLIC_CONFIRMATION_PATH: &str = ".app/local/public-repositories.txt";

/// Whether the person confirmed `repo` for this vault. A public repository is refused until then.
fn public_confirmed(root: &Path, repo: &Repo) -> bool {
    let slug = repo.to_string().to_ascii_lowercase();
    std::fs::read_to_string(root.join(PUBLIC_CONFIRMATION_PATH))
        .is_ok_and(|text| text.lines().any(|line| line.trim() == slug))
}

/// Records the person's confirmation to upload this vault to a public repository.
pub fn confirm_public(root: &Path, repo: &str) -> Result<(), String> {
    let fs = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    let path = VaultPath::new(PUBLIC_CONFIRMATION_PATH).expect("the confirmation path is valid");
    let mut text = block_on(fs.read_to_string(&path)).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&repo.to_ascii_lowercase());
    text.push('\n');
    block_on(fs.write_atomic(&path, text.as_bytes()))
        .map_err(|error| format!("{PUBLIC_CONFIRMATION_PATH} cannot be written: {error}"))
}

/// Removes the credential file, leaving the vault's notes untouched.
pub fn forget_credential(root: &Path) -> Result<(), String> {
    let path = std::path::Path::new(root).join(GITHUB_CREDENTIAL_PATH);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "{GITHUB_CREDENTIAL_PATH} cannot be removed: {error}"
        )),
    }
}

/// The credential is a secret on an otherwise ordinary file system: drop the group and world
/// bits. A failure is reported but does not undo the write, because the file already sits in the
/// reserved tree the sync planner never uploads.
fn restrict_to_owner(root: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = std::path::Path::new(root).join(GITHUB_CREDENTIAL_PATH);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(
            |error| format!("{GITHUB_CREDENTIAL_PATH} is still readable by others: {error}"),
        )?;
    }
    #[cfg(not(unix))]
    let _ = root;
    Ok(())
}

/// The local vault: every file a sync would see, with its bytes, and whether anything was left
/// out of the listing.
///
/// Hidden entries are included on purpose. `Storage::list` skips dot-prefixed names, but the
/// vault's own settings (`.app/settings.toml`) and `.syncignore` travel with the notes, and a
/// snapshot that silently omitted them could plan a deletion for a file it never saw. Symlinks
/// are skipped because following one could read, or delete, something outside the vault; a
/// skipped entry makes the listing incomplete, which stops the planner from inferring deletions
/// and defers conflicts.
#[derive(Debug)]
pub struct LocalListing {
    /// Path and contents, sorted by path.
    pub files: Vec<(VaultPath, Vec<u8>)>,
    /// False when a symlink, an unrepresentable name, or a file that vanished mid-walk was left
    /// out.
    pub complete: bool,
}

/// Reads the local vault.
pub fn collect_local(root: &Path, ignore: &SyncIgnore) -> Result<LocalListing, String> {
    let mut listing = LocalListing {
        files: Vec::new(),
        complete: true,
    };
    walk(root, "", ignore, &mut listing)?;
    listing
        .files
        .sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
    Ok(listing)
}

fn walk(
    root: &Path,
    prefix: &str,
    ignore: &SyncIgnore,
    listing: &mut LocalListing,
) -> Result<(), String> {
    let folder = if prefix.is_empty() {
        root.to_path_buf()
    } else {
        root.join(prefix)
    };
    let entries = std::fs::read_dir(&folder).map_err(|error| {
        format!(
            "cannot read {prefix}: {error}",
            prefix = display_path(prefix)
        )
    })?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "cannot read {prefix}: {error}",
                prefix = display_path(prefix)
            )
        })?;
        names.push(entry.file_name());
    }
    names.sort();
    for name in names {
        let Some(name) = name.to_str() else {
            // A name the vault cannot represent is unknown to the comparison.
            listing.complete = false;
            continue;
        };
        let relative = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        let Ok(path) = VaultPath::new(&relative) else {
            listing.complete = false;
            continue;
        };
        let absolute = root.join(path.as_str());
        let metadata = match std::fs::symlink_metadata(&absolute) {
            Ok(metadata) => metadata,
            // A file removed while the vault is being read is not part of this snapshot, and the
            // snapshot is no longer the whole vault.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                listing.complete = false;
                continue;
            }
            Err(error) => return Err(format!("cannot read {relative}: {error}")),
        };
        if metadata.file_type().is_symlink() {
            listing.complete = false;
            continue;
        }
        if metadata.is_dir() {
            if ignore.is_ignored(&path, true) {
                continue;
            }
            walk(root, path.as_str(), ignore, listing)?;
            continue;
        }
        if ignore.is_file_ignored(&path) {
            continue;
        }
        let content =
            std::fs::read(&absolute).map_err(|error| format!("cannot read {relative}: {error}"))?;
        listing.files.push((path, content));
    }
    Ok(())
}

fn display_path(path: &str) -> &str {
    if path.is_empty() {
        "the vault root"
    } else {
        path
    }
}

/// Reads `.syncignore`. A missing file means no extra rules.
fn read_ignore(fs: &LocalFs) -> Result<SyncIgnore, SyncFailure> {
    let path = VaultPath::new(core_sync::SYNCIGNORE_PATH).expect("the ignore path is valid");
    let source = match block_on(fs.read_to_string(&path)) {
        Ok(source) => source,
        Err(core_vault::VaultError::NotFound { .. }) => String::new(),
        Err(error) => return Err(SyncFailure::Local(format!("{}: {error}", path.as_str()))),
    };
    SyncIgnore::parse(&source).map_err(|error| SyncFailure::Plan(error.to_string()))
}

/// Reads `.app/local/sync-state.json`. A missing file starts an empty baseline.
fn read_state(fs: &LocalFs) -> Result<SyncState, SyncFailure> {
    let path = VaultPath::new(core_sync::SYNC_STATE_PATH).expect("the state path is valid");
    let source = match block_on(fs.read_to_string(&path)) {
        Ok(source) => source,
        Err(core_vault::VaultError::NotFound { .. }) => return Ok(SyncState::new()),
        Err(error) => return Err(SyncFailure::Local(format!("{}: {error}", path.as_str()))),
    };
    SyncState::from_json(&source).map_err(|error| {
        SyncFailure::Plan(format!(
            "{} cannot be read ({error}); delete it to start a fresh baseline",
            path.as_str()
        ))
    })
}

fn write_state(fs: &LocalFs, state: &SyncState) -> Result<(), SyncFailure> {
    let path = VaultPath::new(core_sync::SYNC_STATE_PATH).expect("the state path is valid");
    let text = state
        .to_json()
        .map_err(|error| SyncFailure::Local(format!("{}: {error}", path.as_str())))?;
    block_on(fs.write_atomic(&path, text.as_bytes()))
        .map_err(|error| SyncFailure::Local(format!("{}: {error}", path.as_str())))
}

/// The remote path-to-blob listing, with ignored and unusable paths dropped.
///
/// Returns whether the listing is complete. A truncated tree, or an entry Git allows and a vault
/// path does not, makes it incomplete: the planner then leaves a path absent from the listing
/// alone instead of treating it as deleted.
fn remote_listing(tree: &Tree, ignore: &SyncIgnore) -> (BTreeMap<VaultPath, String>, bool) {
    let mut remote = BTreeMap::new();
    let mut complete = !tree.truncated;
    for entry in &tree.entries {
        if !entry.is_blob() {
            continue;
        }
        let Ok(path) = VaultPath::new(&entry.path) else {
            complete = false;
            continue;
        };
        if ignore.is_file_ignored(&path) {
            continue;
        }
        remote.insert(path, entry.sha.clone());
    }
    (remote, complete)
}

/// Reads the account behind a token, for the panel's "signed in as" line.
pub async fn account<H: HttpClient>(
    http: H,
    token: Token,
    repo: &Repo,
) -> Result<String, SyncFailure> {
    let client = GithubClient::new(http, token);
    let user = client.user().await?;
    let info = client.repo(repo).await?;
    check_push_access(repo, &info)?;
    Ok(user.login)
}

fn check_push_access(repo: &Repo, info: &core_github::RepoInfo) -> Result<(), SyncFailure> {
    if info
        .permissions
        .is_some_and(|permissions| !permissions.push && !permissions.admin)
    {
        return Err(SyncFailure::Refused(format!(
            "the account cannot push to {repo}"
        )));
    }
    Ok(())
}

/// Runs one sync session.
pub async fn sync<H: HttpClient>(
    http: H,
    token: Token,
    run: &Run,
    progress: impl FnMut(Progress),
) -> Result<SyncSummary, SyncFailure> {
    sync_with_policy(http, token, run, false, progress).await
}

pub(super) async fn sync_with_policy<H: HttpClient>(
    http: H,
    token: Token,
    run: &Run,
    private_only: bool,
    mut progress: impl FnMut(Progress),
) -> Result<SyncSummary, SyncFailure> {
    progress(Progress::ReadingVault);
    let root = run.root.as_path();
    let fs = LocalFs::open(root)
        .map_err(|error| SyncFailure::Local(format!("{}: {error}", root.display())))?;
    let ignore = read_ignore(&fs)?;
    let target = SyncTarget::new(run.repo.slug(), run.branch.clone());
    let mut state = read_state(&fs)?;
    if !state.matches_target(&target) {
        state.retarget(target.clone());
    }

    let listing = collect_local(root, &ignore).map_err(SyncFailure::Local)?;
    let local_complete = listing.complete;
    let snapshot = Snapshot::new(listing.files);
    let client = GithubClient::new(http, token);

    progress(Progress::CheckingGitHub);
    let info = client.repo(&run.repo).await?;
    check_push_access(&run.repo, &info)?;
    if private_only && !info.is_selectable_private() {
        return Err(SyncFailure::Refused(
            "An OAuth link requires an active private repository".to_owned(),
        ));
    }
    if !info.private && !public_confirmed(root, &run.repo) {
        return Err(SyncFailure::PublicRepository(run.repo.to_string()));
    }
    let head = remote_head(&client, run, &info.default_branch).await?;
    let commit = client.get_commit(&run.repo, &head).await?;
    let tree = client.get_tree(&run.repo, commit.tree_sha()).await?;
    let (remote, remote_complete) = remote_listing(&tree, &ignore);

    progress(Progress::Comparing);
    let changes = detect_changes(&snapshot.blobs, &state, &target, &remote);
    let remote_contents = read_remote_contents(&client, &run.repo, &remote, &changes).await?;
    let bases = read_bases(&fs, &state, &changes);

    let now = run
        .now
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let plan = plan_changes(&PlanInput {
        local: &snapshot.files,
        local_complete,
        state: &state,
        target: &target,
        remote: &remote,
        remote_complete,
        remote_head: Some(head.as_str()),
        bases: &bases,
        remote_contents: &remote_contents,
        ignore: &ignore,
        merge_extensions: MERGEABLE_EXTENSIONS,
        date: &date_string(now),
    })
    .map_err(|error| SyncFailure::Plan(error.to_string()))?;

    let mut summary = SyncSummary {
        warnings: plan
            .warnings
            .iter()
            .cloned()
            .map(SyncWarning::Plan)
            .collect(),
        ..SyncSummary::default()
    };

    // 1. The plan is only safe while the branch still points at the commit it read. Ask again:
    //    the first answer is a few requests old and another device may have pushed since.
    //    Pull-only work is checked too: a local deletion or overwrite planned from a stale remote
    //    would destroy a note the branch has since restored or changed.
    let destructive = plan
        .deletions
        .iter()
        .any(|deletion| deletion.side == Side::Local)
        || plan
            .downloads
            .iter()
            .any(|download| download.expected_local_blob.is_some());
    if plan.needs_commit || destructive {
        let current = client.get_ref(&run.repo, &run.branch, None).await?;
        let current_head = current
            .git_ref
            .map(|git_ref| git_ref.commit_sha().to_owned());
        if current_head.as_deref() != plan.expected_remote_head.as_deref() {
            return Err(SyncFailure::Refused(
                "another device pushed while the vault was compared; nothing was written, try again"
                    .to_owned(),
            ));
        }
    }

    let mut blocked = Blocked::default();
    let mut written: BTreeMap<VaultPath, Vec<u8>> = BTreeMap::new();
    apply_local_deletions(&fs, &snapshot, &plan, &mut blocked, &mut summary);
    apply_conflict_copies(&fs, &plan, &mut blocked, &mut summary, &mut written);
    apply_uploads(
        &fs,
        &snapshot,
        &plan,
        &mut blocked,
        &mut summary,
        &mut written,
    );

    if plan.needs_commit && !blocked.remote_commit {
        let batch = batch_of(run, &plan, &blocked, now);
        if batch.changes.is_empty() {
            // Every remote change was skipped; do not move the branch for nothing.
            blocked.remote_commit = true;
        } else {
            let result = client
                .commit_batch_with_progress(&run.repo, &batch, |completed, total| {
                    progress(if completed == total {
                        Progress::Publishing
                    } else {
                        Progress::Uploading { completed, total }
                    });
                })
                .await;
            match result {
                Ok(outcome) => {
                    summary.head = Some(outcome.commit);
                    summary.uploaded = plan
                        .uploads
                        .iter()
                        .filter(|upload| !blocked.skips(upload.group))
                        .count();
                    summary.deleted_remotely = plan
                        .deletions
                        .iter()
                        .filter(|deletion| deletion.side == Side::Remote)
                        .count();
                }
                Err(GithubError::NotFastForward { .. }) => {
                    return Err(SyncFailure::Refused(
                        "another device pushed while the batch was committed; try again".to_owned(),
                    ));
                }
                Err(error) => return Err(SyncFailure::Github(error.to_string())),
            }
        }
    }
    summary.head.get_or_insert(head.clone());

    if !plan.needs_commit || !blocked.remote_commit {
        apply_downloads(
            &client,
            &run.repo,
            &fs,
            &snapshot,
            &plan,
            &mut blocked,
            &mut summary,
            &mut written,
            &mut progress,
        )
        .await?;
    }

    progress(Progress::Saving);
    apply_state(&mut state, &plan, &blocked, &snapshot, &mut written);
    write_state(&fs, &state)?;
    let mut cache_warnings = Vec::new();
    cache_bases(&fs, &written, &mut cache_warnings);
    prune_cache(root, &state, &mut cache_warnings);
    summary
        .warnings
        .extend(cache_warnings.into_iter().map(SyncWarning::Detail));
    summary.finished_at = unix_now();

    Ok(summary)
}

/// The remote blobs a conflict needs: the planner merges, or copies, bytes it has read.
async fn read_remote_contents<H: HttpClient>(
    client: &GithubClient<H>,
    repo: &Repo,
    remote: &BTreeMap<VaultPath, String>,
    changes: &[Change],
) -> Result<BlobCache, SyncFailure> {
    let mut contents = BlobCache::new();
    for change in changes {
        if change.kind != ChangeKind::BothModified {
            continue;
        }
        let Some(blob) = remote.get(&change.path) else {
            continue;
        };
        if contents.contains_key(blob) {
            continue;
        }
        let content = client.get_blob(repo, blob).await?;
        contents.insert(blob.clone(), content.content);
    }
    Ok(contents)
}

/// The uploads, copies and remote deletions that survived the preconditions, in commit order.
///
/// Built from the plan rather than from the summary, so a skipped group cannot slip into the
/// commit by counting it as written.
fn batch_of(run: &Run, plan: &SyncPlan, blocked: &Blocked, now: u64) -> Batch {
    let mut changes = Vec::new();
    for upload in &plan.uploads {
        if blocked.skips(upload.group) {
            continue;
        }
        changes.push(FileChange::write(
            upload.path.as_str(),
            upload.content.clone(),
        ));
    }
    for copy in &plan.conflict_copies {
        if blocked.skips(copy.group) {
            continue;
        }
        changes.push(FileChange::write(copy.path.as_str(), copy.content.clone()));
    }
    for deletion in &plan.deletions {
        if deletion.side != Side::Remote {
            continue;
        }
        changes.push(FileChange::delete(deletion.path.as_str()));
    }
    let count = changes.len();
    Batch {
        branch: run.branch.clone(),
        parent: plan.expected_remote_head.clone().unwrap_or_default(),
        message: commit_message(count, &run.device, &timestamp_string(now)),
        changes,
    }
}

/// The remote head, seeding an empty repository so a batch has a parent.
async fn remote_head<H: HttpClient>(
    client: &GithubClient<H>,
    run: &Run,
    default_branch: &str,
) -> Result<String, SyncFailure> {
    match client.get_ref(&run.repo, &run.branch, None).await {
        Ok(answer) => {
            return answer
                .git_ref
                .map(|git_ref| git_ref.commit_sha().to_owned())
                .ok_or_else(|| {
                    SyncFailure::Refused(format!("the repository has no branch {}", run.branch))
                });
        }
        Err(GithubError::EmptyRepository { .. }) => {}
        Err(GithubError::NotFound { .. }) => {
            return Err(SyncFailure::Refused(format!(
                "{} has no branch {}; create it or pick another branch",
                run.repo, run.branch
            )));
        }
        Err(error) => return Err(SyncFailure::Github(error.to_string())),
    }
    if default_branch != run.branch {
        return Err(SyncFailure::Refused(format!(
            "{} is empty and its default branch is {}; create {} first",
            run.repo, default_branch, run.branch
        )));
    }
    client
        .initialize_empty_repo(&run.repo, SEED_PATH, "sync: start the vault repository")
        .await?;
    let answer = client.get_ref(&run.repo, &run.branch, None).await?;
    answer
        .git_ref
        .map(|git_ref| git_ref.commit_sha().to_owned())
        .ok_or_else(|| {
            SyncFailure::Refused(format!(
                "GitHub created {SEED_PATH} but did not report the branch"
            ))
        })
}

/// The local side of the comparison: the files the walk returned and their blob SHAs.
struct Snapshot {
    files: Vec<core_sync::LocalFile>,
    blobs: BTreeMap<VaultPath, String>,
    contents: BTreeMap<VaultPath, Vec<u8>>,
}

impl Snapshot {
    fn new(files: Vec<(VaultPath, Vec<u8>)>) -> Self {
        let mut local = Vec::with_capacity(files.len());
        let mut blobs = BTreeMap::new();
        let mut contents = BTreeMap::new();
        for (path, content) in files {
            blobs.insert(path.clone(), blob_sha(&content));
            contents.insert(path.clone(), content.clone());
            local.push(core_sync::LocalFile { path, content });
        }
        Self {
            files: local,
            blobs,
            contents,
        }
    }

    /// Whether the file still holds the blob the plan expected.
    fn matches(&self, path: &VaultPath, expected: &str) -> bool {
        self.blobs.get(path).is_some_and(|blob| blob == expected)
    }

    fn bytes(&self, path: &VaultPath) -> Option<&[u8]> {
        self.contents.get(path).map(Vec::as_slice)
    }
}

/// What the plan may no longer do after a precondition failed.
#[derive(Default)]
struct Blocked {
    groups: BTreeSet<u32>,
    remote_commit: bool,
    state_paths: BTreeSet<VaultPath>,
}

impl Blocked {
    fn skips(&self, group: u32) -> bool {
        self.remote_commit || self.groups.contains(&group)
    }

    /// Records what a failed action forces the caller to skip.
    fn abort(&mut self, plan: &SyncPlan, action: PlanAction<'_>) {
        let scope = plan.abort_scope(action);
        self.remote_commit |= scope.remote_commit;
        self.groups.extend(scope.groups);
        self.state_paths.extend(scope.state_paths);
    }
}

fn note_skip(summary: &mut SyncSummary, path: &VaultPath, reason: &str) {
    summary
        .warnings
        .push(SyncWarning::Detail(format!("{} {reason}", path.as_str())));
}

fn apply_local_deletions(
    fs: &LocalFs,
    snapshot: &Snapshot,
    plan: &SyncPlan,
    blocked: &mut Blocked,
    summary: &mut SyncSummary,
) {
    for deletion in &plan.deletions {
        if deletion.side != Side::Local {
            continue;
        }
        // The plan only deletes when the file still holds the blob it compared. A file edited
        // since then keeps its place locally and the path keeps its old baseline.
        let expected = deletion.expected_local_blob.as_deref().unwrap_or_default();
        // Read the file again right before the move: the snapshot is as old as the remote
        // requests, and a note edited or replaced since then must stay where it is.
        let current = block_on(fs.read(&deletion.path)).ok();
        if !snapshot.matches(&deletion.path, expected)
            || current.is_none_or(|bytes| blob_sha(&bytes) != expected)
        {
            blocked.state_paths.insert(deletion.path.clone());
            note_skip(
                summary,
                &deletion.path,
                "changed while syncing, so it stayed",
            );
            continue;
        }
        if let Err(error) = block_on(fs.delete(&deletion.path)) {
            blocked.state_paths.insert(deletion.path.clone());
            note_skip(
                summary,
                &deletion.path,
                &format!("could not be removed: {error}"),
            );
            continue;
        }
        summary.deleted_locally += 1;
    }
}

fn apply_conflict_copies(
    fs: &LocalFs,
    plan: &SyncPlan,
    blocked: &mut Blocked,
    summary: &mut SyncSummary,
    written: &mut BTreeMap<VaultPath, Vec<u8>>,
) {
    for copy in &plan.conflict_copies {
        if blocked.skips(copy.group) {
            continue;
        }
        // The copy path must be free: writing over something would destroy a file the plan never
        // looked at.
        match block_on(fs.create_new(&copy.path, &copy.content)) {
            Ok(()) => {
                summary.copies.push(copy.path.as_str().to_owned());
                written.insert(copy.path.clone(), copy.content.clone());
            }
            Err(error) => {
                blocked.abort(plan, PlanAction::ConflictCopy(copy));
                note_skip(
                    summary,
                    &copy.path,
                    &format!("could not be written, so the remote version was left alone: {error}"),
                );
            }
        }
    }
}

fn apply_uploads(
    fs: &LocalFs,
    snapshot: &Snapshot,
    plan: &SyncPlan,
    blocked: &mut Blocked,
    summary: &mut SyncSummary,
    written: &mut BTreeMap<VaultPath, Vec<u8>>,
) {
    for upload in &plan.uploads {
        if blocked.skips(upload.group) {
            continue;
        }
        let Some(expected) = snapshot.bytes(&upload.path) else {
            blocked.abort(plan, PlanAction::Upload(upload));
            note_skip(summary, &upload.path, "is no longer in the vault");
            continue;
        };
        if blob_sha(expected) != upload.expected_local_blob {
            blocked.abort(plan, PlanAction::Upload(upload));
            note_skip(
                summary,
                &upload.path,
                "changed while syncing, so it was not replaced",
            );
            continue;
        }
        if upload.content == expected {
            // The planner wants the bytes the file already holds: writing would only move the
            // original into `.trash` for no gain.
            written.insert(upload.path.clone(), upload.content.clone());
            continue;
        }
        match block_on(fs.replace_if(&upload.path, expected, &upload.content)) {
            Ok(core_vault::ReplaceOutcome::Replaced) => {
                written.insert(upload.path.clone(), upload.content.clone());
            }
            Ok(core_vault::ReplaceOutcome::Changed) => {
                blocked.abort(plan, PlanAction::Upload(upload));
                note_skip(
                    summary,
                    &upload.path,
                    "changed while syncing, so it was not replaced",
                );
            }
            Err(error) => {
                blocked.abort(plan, PlanAction::Upload(upload));
                note_skip(
                    summary,
                    &upload.path,
                    &format!("could not be written: {error}"),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn apply_downloads<H: HttpClient>(
    client: &GithubClient<H>,
    repo: &Repo,
    fs: &LocalFs,
    snapshot: &Snapshot,
    plan: &SyncPlan,
    blocked: &mut Blocked,
    summary: &mut SyncSummary,
    written: &mut BTreeMap<VaultPath, Vec<u8>>,
    progress: &mut impl FnMut(Progress),
) -> Result<(), SyncFailure> {
    let total = plan.downloads.len();
    for (completed, download) in plan.downloads.iter().enumerate() {
        progress(Progress::Downloading { completed, total });
        if blocked.skips(download.group) {
            continue;
        }
        let content = match client.get_blob(repo, &download.blob).await {
            Ok(blob) => blob.content,
            Err(error) => {
                note_skip(
                    summary,
                    &download.path,
                    &format!("could not be fetched: {error}"),
                );
                blocked.abort(plan, PlanAction::Download(download));
                continue;
            }
        };
        let placed = match &download.expected_local_blob {
            Some(expected) => {
                if !snapshot.matches(&download.path, expected) {
                    Err("changed while syncing, so the remote version was not written".to_owned())
                } else {
                    let expected_bytes = snapshot.bytes(&download.path).unwrap_or_default();
                    match block_on(fs.replace_if(&download.path, expected_bytes, &content)) {
                        Ok(core_vault::ReplaceOutcome::Replaced) => Ok(()),
                        Ok(core_vault::ReplaceOutcome::Changed) => Err(
                            "changed while syncing, so the remote version was not written"
                                .to_owned(),
                        ),
                        Err(error) => Err(format!("could not be written: {error}")),
                    }
                }
            }
            None => block_on(fs.create_new(&download.path, &content))
                .map_err(|error| format!("could not be written: {error}")),
        };
        match placed {
            Ok(()) => {
                summary.downloaded += 1;
                written.insert(download.path.clone(), content);
            }
            Err(reason) => {
                blocked.abort(plan, PlanAction::Download(download));
                note_skip(summary, &download.path, &reason);
            }
        }
    }
    Ok(())
}

/// Applies the new baselines, and collects the contents the next merge needs.
///
/// A path whose baseline is new keeps the bytes this session placed or confirmed: an upload's
/// merged text, a copy, a download, or the local file that already matched the remote.
fn apply_state(
    state: &mut SyncState,
    plan: &SyncPlan,
    blocked: &Blocked,
    snapshot: &Snapshot,
    written: &mut BTreeMap<VaultPath, Vec<u8>>,
) {
    // A download that did not happen (skipped by a cancelled remote commit, or failed) must leave
    // its entry alone, so the next run downloads it instead of reading the stale file as an edit.
    let skipped_downloads: BTreeSet<VaultPath> = plan
        .downloads
        .iter()
        .filter(|download| !written.contains_key(&download.path))
        .map(|download| download.path.clone())
        .collect();
    for update in &plan.state_updates {
        let path = match update {
            StateUpdate::Set { path, .. } | StateUpdate::Remove { path } => path,
        };
        if blocked.state_paths.contains(path) || skipped_downloads.contains(path) {
            continue;
        }
        match update {
            StateUpdate::Set { path, blob } => {
                let fresh = state.blob(path) != Some(blob.as_str());
                if fresh
                    && !written.contains_key(path)
                    && let Some(content) = snapshot.bytes(path)
                {
                    written.insert(path.clone(), content.to_vec());
                }
                state.set_blob(path, blob.clone());
            }
            StateUpdate::Remove { path } => {
                state.remove(path);
            }
        }
    }
}

/// Writes the base blobs of the new baselines into `.app/cache/`, where the next plan looks for
/// a three-way merge base. A failure here only costs a future merge, so it is a warning.
fn cache_bases(fs: &LocalFs, written: &BTreeMap<VaultPath, Vec<u8>>, warnings: &mut Vec<String>) {
    for (path, content) in written {
        let blob = blob_sha(content);
        let Ok(cache_path) = VaultPath::new(&format!("{CACHE_DIR}/{blob}")) else {
            continue;
        };
        if let Err(error) = block_on(fs.write_atomic(&cache_path, content)) {
            warnings.push(format!(
                "could not cache the merge base of {} ({error})",
                path.as_str()
            ));
        }
    }
}

/// Removes the base blobs in `.app/cache/` that the written state no longer references.
///
/// The cache is keyed by blob SHA, so only file names shaped like one are considered: a stray
/// file the vault never wrote is left alone. Cleanup happens after the state is durable, and a
/// failure only costs disk space, so it is reported as a warning instead of failing the sync.
fn prune_cache(root: &Path, state: &SyncState, warnings: &mut Vec<String>) {
    let folder = root.join(CACHE_DIR);
    let entries = match std::fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            warnings.push(format!(
                "could not inspect the base blobs in {CACHE_DIR} ({error})"
            ));
            return;
        }
    };
    let mut cache = BlobCache::new();
    for entry in entries {
        let Ok(entry) = entry else {
            warnings.push(format!("could not list a base blob in {CACHE_DIR}"));
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_blob_sha(&name) || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        // Only the keys matter; reading every cached note back to prune would cost the bytes.
        cache.insert(name, Vec::new());
    }
    for sha in core_sync::stale_cache_blobs(&cache, state) {
        let path = folder.join(&sha);
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            warnings.push(format!(
                "could not remove the stale base blob {sha} ({error})"
            ));
        }
    }
}

/// Whether `name` is a lowercase, 40-character git blob SHA.
fn is_blob_sha(name: &str) -> bool {
    name.len() == 40
        && name
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Reads the base contents the plan needs: one `Vec<u8>` per blob the sync state remembers for a
/// path whose baseline matters. A missing cache entry only prevents a merge.
fn read_bases(fs: &LocalFs, state: &SyncState, changes: &[Change]) -> BlobCache {
    let mut bases = BlobCache::new();
    for change in changes {
        let Some(blob) = state.blob(&change.path) else {
            continue;
        };
        if bases.contains_key(blob) {
            continue;
        }
        let Ok(path) = VaultPath::new(&format!("{CACHE_DIR}/{blob}")) else {
            continue;
        };
        if let Ok(content) = block_on(fs.read(&path)) {
            bases.insert(blob.to_owned(), content);
        }
    }
    bases
}

/// The local date, `YYYY-MM-DD`, used in conflict copy names.
pub fn date_string(seconds: u64) -> String {
    let (year, month, day, _, _, _) = civil_time(seconds);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `YYYY-MM-DD HH:MM UTC`, the commit message's timestamp.
pub fn timestamp_string(seconds: u64) -> String {
    let (year, month, day, hour, minute, _) = civil_time(seconds);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

/// Splits seconds since the epoch into UTC fields.
///
/// The sync engine has no timezone database, so times are UTC. A conflict copy made a few minutes
/// around local midnight therefore carries the UTC date; the path is still unique.
pub fn civil_time(seconds: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    (
        year,
        month,
        day,
        (rest / 3_600) as u32,
        ((rest % 3_600) / 60) as u32,
        (rest % 60) as u32,
    )
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

/// The device name the commit message carries.
pub fn device_name() -> String {
    for variable in ["MARGEN_DEVICE_NAME", "HOSTNAME", "COMPUTERNAME"] {
        if let Ok(value) = std::env::var(variable) {
            let value = value.trim();
            if !value.is_empty() {
                return value.to_owned();
            }
        }
    }
    "this device".to_owned()
}

/// Seconds since the Unix epoch, or 0 for a clock before it.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
pub(super) mod tests;
