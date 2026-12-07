//! Config directory resolution, atomic credential store, file locking, and token freshness (#271).

use crate::cli::{CloudError, ExitCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Current `credentials.json` schema version.
pub const CREDENTIALS_SCHEMA_VERSION: u32 = 1;

/// Refresh proactively when an access token expires within 5 minutes.
pub const PROACTIVE_REFRESH_WINDOW_SECS: u64 = 300;

/// Maximum wait time to acquire `credentials.lock`.
pub const CREDENTIALS_LOCK_TIMEOUT: Duration = Duration::from_secs(30);

/// Daily cooldown for `Slice-CLI-Latest` update notices.
pub const UPDATE_NOTICE_COOLDOWN_SECS: u64 = 86_400;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Single named profile entry inside `credentials.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileCredentials {
    pub api_url: String,
    pub account_id: String,
    pub email: String,
    pub access_token: String,
    pub access_expires_at: u64,
    pub refresh_token: String,
    pub refresh_expires_at: u64,
    pub scopes: Vec<String>,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

/// Top-level `credentials.json` file stored under the user's config directory.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CredentialsFile {
    pub version: u32,
    pub default: String,
    pub profiles: BTreeMap<String, ProfileCredentials>,
}

impl Default for CredentialsFile {
    fn default() -> Self {
        Self {
            version: CREDENTIALS_SCHEMA_VERSION,
            default: "default".to_string(),
            profiles: BTreeMap::new(),
        }
    }
}

/// Non-secret CLI state stored in `state.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StateFile {
    #[serde(default)]
    pub last_update_notice_at: Option<u64>,
    #[serde(default)]
    pub last_seen_latest_version: Option<String>,
}

/// Resolved credential ready for an API request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedAuth {
    /// Explicit `SLICE_API_KEY` environment variable (bypasses credential store and refresh).
    ApiKey { token: String },
    /// Logged-in profile from `credentials.json`.
    Profile {
        profile_name: String,
        creds: ProfileCredentials,
    },
}

impl ResolvedAuth {
    pub fn bearer_token(&self) -> &str {
        match self {
            ResolvedAuth::ApiKey { token } => token,
            ResolvedAuth::Profile { creds, .. } => &creds.access_token,
        }
    }

    pub fn is_api_key(&self) -> bool {
        matches!(self, ResolvedAuth::ApiKey { .. })
    }
}

/// Refreshed token pair returned by an OAuth refresh endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshedTokens {
    pub access_token: String,
    pub access_expires_at: u64,
    pub refresh_token: String,
    pub refresh_expires_at: u64,
}

/// Returns current UNIX timestamp in seconds.
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Resolves the Slice config directory without touching the filesystem.
///
/// Precedence:
/// 1. `SLICE_CONFIG_DIR`
/// 2. macOS: `$XDG_CONFIG_HOME/slice` if set, else `$HOME/Library/Application Support/slice`
/// 3. Linux/BSD/other Unix: `$XDG_CONFIG_HOME/slice` if set, else `$HOME/.config/slice`
/// 4. Windows: `%APPDATA%\slice`
pub fn resolve_config_dir() -> Result<PathBuf, CloudError> {
    if let Some(dir) = non_empty_env("SLICE_CONFIG_DIR") {
        return Ok(PathBuf::from(dir));
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = non_empty_env("APPDATA") {
            return Ok(PathBuf::from(appdata).join("slice"));
        }
        Err(CloudError::new(
            "config_dir_unavailable",
            "cannot resolve Slice config directory: neither SLICE_CONFIG_DIR nor APPDATA is set",
            ExitCode::Unexpected,
        ))
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(xdg) = non_empty_env("XDG_CONFIG_HOME") {
            return Ok(PathBuf::from(xdg).join("slice"));
        }
        if let Some(home) = non_empty_env("HOME") {
            return Ok(PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("slice"));
        }
        Err(CloudError::new(
            "config_dir_unavailable",
            "cannot resolve Slice config directory: none of SLICE_CONFIG_DIR, XDG_CONFIG_HOME, or HOME is set",
            ExitCode::Unexpected,
        ))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = non_empty_env("XDG_CONFIG_HOME") {
            return Ok(PathBuf::from(xdg).join("slice"));
        }
        if let Some(home) = non_empty_env("HOME") {
            return Ok(PathBuf::from(home).join(".config").join("slice"));
        }
        Err(CloudError::new(
            "config_dir_unavailable",
            "cannot resolve Slice config directory: none of SLICE_CONFIG_DIR, XDG_CONFIG_HOME, or HOME is set",
            ExitCode::Unexpected,
        ))
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// Manages `credentials.json`, `state.json`, and `credentials.lock` under a config directory.
#[derive(Debug, Clone)]
pub struct CredentialStore {
    dir: PathBuf,
}

impl CredentialStore {
    pub fn open_default() -> Result<Self, CloudError> {
        Ok(Self {
            dir: resolve_config_dir()?,
        })
    }

    pub fn from_dir(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn credentials_path(&self) -> PathBuf {
        self.dir.join("credentials.json")
    }

    pub fn state_path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    pub fn lock_path(&self) -> PathBuf {
        self.dir.join("credentials.lock")
    }

    /// Creates the config directory if absent (`0700` on Unix; user-profile ACL on Windows).
    pub fn ensure_dir(&self) -> Result<(), CloudError> {
        fs::create_dir_all(&self.dir).map_err(|e| {
            CloudError::new(
                "config_dir_create_failed",
                format!(
                    "failed to create Slice config directory '{}': {}",
                    self.dir.display(),
                    e
                ),
                ExitCode::Unexpected,
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::Permissions::from_mode(0o700);
            fs::set_permissions(&self.dir, perms).map_err(|e| {
                CloudError::new(
                    "config_dir_perms_failed",
                    format!(
                        "failed to set 0700 permissions on '{}': {}",
                        self.dir.display(),
                        e
                    ),
                    ExitCode::Unexpected,
                )
            })?;
        }
        Ok(())
    }

    /// Acquires an exclusive file lock on `credentials.lock` with a bounded timeout.
    pub fn acquire_lock(&self, timeout: Duration) -> Result<CredentialsLockGuard, CloudError> {
        self.ensure_dir()?;
        let lock_path = self.lock_path();
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| {
                CloudError::new(
                    "credentials_lock_open_failed",
                    format!(
                        "failed to open credentials lock '{}': {}",
                        lock_path.display(),
                        e
                    ),
                    ExitCode::Unexpected,
                )
            })?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&lock_path, fs::Permissions::from_mode(0o600));
        }

        let deadline = Instant::now() + timeout;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(CredentialsLockGuard { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err(CloudError::new(
                            "credentials_lock_timeout",
                            format!(
                                "timed out after {}s waiting for credentials lock '{}'",
                                timeout.as_secs(),
                                lock_path.display()
                            ),
                            ExitCode::Unexpected,
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(CloudError::new(
                        "credentials_lock_failed",
                        format!(
                            "failed to lock credentials file '{}': {}",
                            lock_path.display(),
                            e
                        ),
                        ExitCode::Unexpected,
                    ));
                }
            }
        }
    }

    /// Reads `credentials.json`, failing closed on unreadable, corrupt, wrong-version,
    /// or overly permissive (Unix `mode & 0o077 != 0`) files.
    /// Returns `Ok(None)` only when the file does not exist.
    pub fn load_credentials(&self) -> Result<Option<CredentialsFile>, CloudError> {
        let path = self.credentials_path();
        if !path.exists() {
            return Ok(None);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::metadata(&path).map_err(|e| {
                CloudError::auth(
                    "credentials_unreadable",
                    format!(
                        "cannot stat credentials file '{}': {} (fix permissions or run 'slice cloud logout')",
                        path.display(),
                        e
                    ),
                )
            })?;
            let mode = meta.permissions().mode() & 0o777;
            if (mode & 0o077) != 0 {
                return Err(CloudError::auth(
                    "credentials_insecure_permissions",
                    format!(
                        "credentials file '{}' has insecure permissions {:04o}; run 'chmod 600 {}' or 'slice cloud logout'",
                        path.display(),
                        mode,
                        path.display()
                    ),
                ));
            }
        }

        let raw = fs::read_to_string(&path).map_err(|e| {
            CloudError::auth(
                "credentials_unreadable",
                format!(
                    "cannot read credentials file '{}': {} (fix permissions or run 'slice cloud logout')",
                    path.display(),
                    e
                ),
            )
        })?;

        let parsed: CredentialsFile = serde_json::from_str(&raw).map_err(|e| {
            CloudError::auth(
                "credentials_corrupt",
                format!(
                    "malformed credentials file '{}': {} (remove the file or run 'slice cloud logout')",
                    path.display(),
                    e
                ),
            )
        })?;

        if parsed.version != CREDENTIALS_SCHEMA_VERSION {
            return Err(CloudError::auth(
                "credentials_unsupported_version",
                format!(
                    "unsupported credentials file version {} in '{}' (expected {}); upgrade slice or run 'slice cloud logout'",
                    parsed.version,
                    path.display(),
                    CREDENTIALS_SCHEMA_VERSION
                ),
            ));
        }

        Ok(Some(parsed))
    }

    /// Atomically writes `credentials.json` (`tmp-<pid>-<seq>` -> `sync_all` -> rename)
    /// with `0600` permissions on Unix.
    pub fn save_credentials(&self, creds: &CredentialsFile) -> Result<(), CloudError> {
        self.ensure_dir()?;
        let bytes = serde_json::to_vec_pretty(creds).map_err(|e| {
            CloudError::new(
                "credentials_serialize_failed",
                format!("failed to serialize credentials: {}", e),
                ExitCode::Unexpected,
            )
        })?;
        self.atomic_write(&self.credentials_path(), &bytes, true)
    }

    /// Deletes `credentials.json` if present.
    pub fn delete_credentials(&self) -> Result<(), CloudError> {
        let path = self.credentials_path();
        if path.exists() {
            fs::remove_file(&path).map_err(|e| {
                CloudError::new(
                    "credentials_delete_failed",
                    format!("failed to delete '{}': {}", path.display(), e),
                    ExitCode::Unexpected,
                )
            })?;
        }
        Ok(())
    }

    /// Loads `state.json` (non-secret CLI metadata). Returns default if missing; fails closed if corrupt.
    pub fn load_state(&self) -> Result<StateFile, CloudError> {
        let path = self.state_path();
        if !path.exists() {
            return Ok(StateFile::default());
        }
        let raw = fs::read_to_string(&path).map_err(|e| {
            CloudError::new(
                "state_unreadable",
                format!("cannot read state file '{}': {}", path.display(), e),
                ExitCode::Unexpected,
            )
        })?;
        serde_json::from_str(&raw).map_err(|e| {
            CloudError::new(
                "state_corrupt",
                format!("malformed state file '{}': {}", path.display(), e),
                ExitCode::Unexpected,
            )
        })
    }

    /// Atomically writes `state.json`.
    pub fn save_state(&self, state: &StateFile) -> Result<(), CloudError> {
        self.ensure_dir()?;
        let bytes = serde_json::to_vec_pretty(state).map_err(|e| {
            CloudError::new(
                "state_serialize_failed",
                format!("failed to serialize state: {}", e),
                ExitCode::Unexpected,
            )
        })?;
        self.atomic_write(&self.state_path(), &bytes, false)
    }

    /// Returns `true` (and records the current timestamp in `state.json`) if an update notice
    /// for `latest_version` should be displayed on stderr (at most once per 24 hours).
    pub fn should_emit_update_notice(&self, latest_version: &str, now_secs: u64) -> bool {
        let Ok(mut state) = self.load_state() else {
            return false;
        };
        if let Some(last) = state.last_update_notice_at
            && now_secs.saturating_sub(last) < UPDATE_NOTICE_COOLDOWN_SECS
        {
            return false;
        }
        state.last_update_notice_at = Some(now_secs);
        state.last_seen_latest_version = Some(latest_version.to_string());
        let _ = self.save_state(&state);
        true
    }

    fn atomic_write(
        &self,
        target: &Path,
        bytes: &[u8],
        restrict_0600: bool,
    ) -> Result<(), CloudError> {
        #[cfg(not(unix))]
        let _ = restrict_0600;
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let file_name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("slice.json");
        let tmp_path = self
            .dir
            .join(format!("{}.tmp-{}-{}", file_name, std::process::id(), seq));

        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        if restrict_0600 {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp_path).map_err(|e| {
            CloudError::new(
                "atomic_write_open_failed",
                format!("failed to create temp file '{}': {}", tmp_path.display(), e),
                ExitCode::Unexpected,
            )
        })?;

        if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
            let _ = fs::remove_file(&tmp_path);
            return Err(CloudError::new(
                "atomic_write_failed",
                format!("failed to write temp file '{}': {}", tmp_path.display(), e),
                ExitCode::Unexpected,
            ));
        }
        drop(f);

        #[cfg(unix)]
        if restrict_0600 {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
        }

        if let Err(e) = fs::rename(&tmp_path, target) {
            #[cfg(windows)]
            {
                // On Windows, fs::rename may fail if target already exists on some filesystems.
                let _ = fs::remove_file(target);
                if let Err(e2) = fs::rename(&tmp_path, target) {
                    let _ = fs::remove_file(&tmp_path);
                    return Err(CloudError::new(
                        "atomic_rename_failed",
                        format!(
                            "failed to replace '{}': {} (fallback: {})",
                            target.display(),
                            e,
                            e2
                        ),
                        ExitCode::Unexpected,
                    ));
                }
                return Ok(());
            }
            #[cfg(not(windows))]
            {
                let _ = fs::remove_file(&tmp_path);
                return Err(CloudError::new(
                    "atomic_rename_failed",
                    format!("failed to atomically replace '{}': {}", target.display(), e),
                    ExitCode::Unexpected,
                ));
            }
        }
        Ok(())
    }

    /// Resolves the active credential following strict precedence:
    /// 1. `SLICE_API_KEY` env var (skips credential store and refresh completely)
    /// 2. `--profile <name>` flag
    /// 3. `SLICE_PROFILE` env var
    /// 4. `credentials.json` `default` profile
    pub fn resolve_auth(&self, cli_profile: Option<&str>) -> Result<ResolvedAuth, CloudError> {
        if let Some(key) = non_empty_env("SLICE_API_KEY") {
            return Ok(ResolvedAuth::ApiKey { token: key });
        }

        let creds_file = self.load_credentials()?.ok_or_else(|| {
            CloudError::auth(
                "not_logged_in",
                "not logged in to Slice Cloud; run 'slice cloud login' or set SLICE_API_KEY",
            )
        })?;

        let selected = cli_profile
            .map(str::to_string)
            .or_else(|| non_empty_env("SLICE_PROFILE"))
            .unwrap_or_else(|| creds_file.default.clone());

        let profile = creds_file.profiles.get(&selected).cloned().ok_or_else(|| {
            CloudError::auth(
                "profile_not_found",
                format!(
                    "credential profile '{}' not found in '{}'; run 'slice cloud login --profile {}'",
                    selected,
                    self.credentials_path().display(),
                    selected
                ),
            )
        })?;

        Ok(ResolvedAuth::Profile {
            profile_name: selected,
            creds: profile,
        })
    }

    /// Resolves a fresh credential, proactively refreshing under `credentials.lock` when the
    /// access token expires within `PROACTIVE_REFRESH_WINDOW_SECS` (5 minutes).
    ///
    /// Re-reads `credentials.json` after acquiring the lock so concurrent processes never
    /// spend the same rotating refresh token twice.
    pub fn resolve_fresh_auth<F>(
        &self,
        cli_profile: Option<&str>,
        now_secs: u64,
        refresh_fn: F,
    ) -> Result<ResolvedAuth, CloudError>
    where
        F: FnOnce(&ProfileCredentials) -> Result<RefreshedTokens, CloudError>,
    {
        let auth = self.resolve_auth(cli_profile)?;
        let ResolvedAuth::Profile {
            profile_name,
            creds,
        } = auth
        else {
            return Ok(auth);
        };

        if creds.access_expires_at > now_secs.saturating_add(PROACTIVE_REFRESH_WINDOW_SECS) {
            return Ok(ResolvedAuth::Profile {
                profile_name,
                creds,
            });
        }

        self.refresh_profile_locked(&profile_name, now_secs, false, refresh_fn)
    }

    /// Refreshes a profile under `credentials.lock`.
    /// When `force` is `false`, skips the network refresh if another process already refreshed
    /// the token while waiting for the lock.
    pub fn refresh_profile_locked<F>(
        &self,
        profile_name: &str,
        now_secs: u64,
        force: bool,
        refresh_fn: F,
    ) -> Result<ResolvedAuth, CloudError>
    where
        F: FnOnce(&ProfileCredentials) -> Result<RefreshedTokens, CloudError>,
    {
        let _guard = self.acquire_lock(CREDENTIALS_LOCK_TIMEOUT)?;
        let mut creds_file = self.load_credentials()?.ok_or_else(|| {
            CloudError::auth(
                "not_logged_in",
                "credentials were removed while waiting for lock; run 'slice cloud login'",
            )
        })?;
        let current = creds_file
            .profiles
            .get(profile_name)
            .cloned()
            .ok_or_else(|| {
                CloudError::auth(
                    "profile_not_found",
                    format!("credential profile '{}' not found", profile_name),
                )
            })?;

        if !force
            && current.access_expires_at > now_secs.saturating_add(PROACTIVE_REFRESH_WINDOW_SECS)
        {
            return Ok(ResolvedAuth::Profile {
                profile_name: profile_name.to_string(),
                creds: current,
            });
        }

        if current.refresh_token.is_empty()
            || (current.refresh_expires_at > 0 && current.refresh_expires_at <= now_secs)
        {
            return Err(CloudError::auth(
                "session_expired",
                "Slice Cloud refresh token has expired; run 'slice cloud login'",
            ));
        }

        let refreshed = refresh_fn(&current)?;
        let mut updated = current;
        updated.access_token = refreshed.access_token;
        updated.access_expires_at = refreshed.access_expires_at;
        updated.refresh_token = refreshed.refresh_token;
        updated.refresh_expires_at = refreshed.refresh_expires_at;
        creds_file
            .profiles
            .insert(profile_name.to_string(), updated.clone());
        self.save_credentials(&creds_file)?;

        Ok(ResolvedAuth::Profile {
            profile_name: profile_name.to_string(),
            creds: updated,
        })
    }
}

/// Exclusive file lock guard over `credentials.lock`; automatically unlocks on drop.
pub struct CredentialsLockGuard {
    _file: File,
}
