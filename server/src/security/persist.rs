//! `gxserver/auth/security.json`: the owner keys, approver keys and session token hashes that
//! must survive a gxserver restart (zmx sessions outlive it and keep their token).
//!
//! Written whole, through a temporary file and a rename, mode 0600 in the 0700 auth folder.
//! The projects the owner let an agent session reach are written too, until that session is
//! closed or deleted. Owner session tokens are never written (only their hashes): they live only in
//! the desktop app's memory. Approval requests are saved beside it, in `approval-requests.json`
//! (`approvals.rs`), the same way.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use ghostex_gx_protocol::approval::ApproverKey;
use serde::{Deserialize, Serialize};

use super::SessionRole;

pub const SECURITY_FILE_NAME: &str = "security.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedSecurity {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub owner_keys: Vec<ApproverKey>,
    #[serde(default)]
    pub approver_keys: Vec<ApproverKey>,
    #[serde(default)]
    pub session_tokens: Vec<PersistedSessionToken>,
    /// The desktop's owner sessions, as hashes only: the token itself lives in the app's memory.
    #[serde(default)]
    pub owner_sessions: Vec<PersistedOwnerSession>,
    /// Connected computers the owner approved, by server id, with when (ms).
    #[serde(default)]
    pub approved_computers: std::collections::BTreeMap<String, u64>,
    /// Approvals kept for good once given ("ask once and remember", `security::policy`), by key,
    /// with when (ms). Older gxservers ignore it.
    #[serde(default)]
    pub remembered_approvals: std::collections::BTreeMap<String, u64>,
    /// Owner keys that open door sessions only (enrolled with `scope: "door"`, review M2 in
    /// security/policy.rs). Older gxservers ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub door_only_keys: Vec<String>,
    /// Door sessions (hashes only, with their device and when they lapse). Kept apart from
    /// `ownerSessions`, so an older gxserver started on this file knows none of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub door_sessions: Vec<PersistedDoorSession>,
    /// Owner keys retired by `/api/approveWithOwnerKey` (they sign nothing here again). Older
    /// gxservers ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired_owner_keys: Vec<String>,
    /// Owner keys this computer's own app enrolled (it carried the one-time value the app hands
    /// gxserver as it starts it): never retired. Older gxservers ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub app_owner_keys: Vec<String>,
    /// Door-only owner keys enrolled headlessly via a paired computer's `managerProof`, mapped
    /// `key_id -> paired_device_id`, so removing that paired computer also retires its derived
    /// door keys and drops their sessions. Older gxservers ignore it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub trusted_manager_keys: std::collections::BTreeMap<String, String>,
    // 11.1.1 and 11.1.2 also saved `approvedProjectReach` (the retired "reach another project"
    // approvals); an old file still loads, the field is ignored, and the next save drops it.
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedOwnerSession {
    pub hash: String,
    pub device_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedDoorSession {
    pub hash: String,
    pub device_id: String,
    pub until_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedSessionToken {
    /// The session's `gxs_` token (see `session_tokens.rs` for why it is kept whole).
    pub token: String,
    pub project_id: String,
    pub session_id: String,
    pub role: SessionRole,
    /// The file the session reads the token from (`session_token_files.rs`); `None` for a session
    /// an older gxserver started, which has the token in its environment. Older gxservers drop it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Whether this gxserver or a newer one made the token, so the session's Native host has a
    /// channel secret made from it (`acp::channel::verify_channel_secret`). Older gxservers drop it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub channel_secret_from_token: bool,
}

pub fn security_file(auth_dir: &Path) -> PathBuf {
    auth_dir.join(SECURITY_FILE_NAME)
}

/// The saved state, or an empty one when the file is missing. A file that can't be parsed is
/// an error: starting empty would silently drop every enrolled key and session token.
pub fn load(path: &Path) -> io::Result<PersistedSecurity> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(PersistedSecurity::default()),
        Err(error) => Err(error),
    }
}

pub fn save(path: &Path, state: &PersistedSecurity) -> io::Result<()> {
    let mut state = state.clone();
    state.version = 1;
    let text = serde_json::to_string_pretty(&state).map_err(io::Error::other)?;
    write_file_private(path, text.as_bytes())
}

/// Writes `bytes` to `path` whole, through a temporary file and a rename, mode 0600.
pub fn write_file_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    write_private(&temp, bytes)
        .and_then(|()| fs::rename(&temp, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
    }
    #[cfg(not(unix))]
    {
        use std::io::Write;
        let mut file = fs::File::create(path)?;
        crate::platform::owner_only::restrict_file(path);
        file.write_all(bytes)
    }
}
