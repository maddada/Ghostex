//! What a coordinator handed one of its threads to read: the file its brief came from, and that
//! file's folder.
//!
//! CDXC:NativeApprovals 2026-11-29 DECISION:
//! User, after Native Claude chats started asking before a read outside the project (acp/claude_flagged.rs): "a Native Claude thread (read-only or below Full) must not get a card for reading its own brief and scratch folder under ~/.local/share/agent-work/... that Ghostex or its coordinator gave it. Make the folders Ghostex itself hands a session (its brief or body file's folder, attachment folders it already approves) read without a card, scoped to reads only and to that session, never a general agent-work allow." So `ghostex coordinator start-thread --body-file <file>` and a coordinator's `ghostex agents send <its thread> --body-file <file>` hand that thread the file and its folder, and a Native Claude chat reads inside them without a card.
//! WHY only a coordinator to its own thread: gxserver knows that caller by its session token (the CLI in the user's own terminal shares one token with every agent that dropped its variables, `Principal::LocalAgent`), and a thread's coordinator already writes its task. A session can never hand itself a folder, and one session's grant is read by no other.
//! WHY the folder is left out for some files (the file alone is handed then): a brief saved in the home folder, a temp folder's top, `agent-work` or one project's top inside it, or a folder that holds keys and sign-ins would hand the thread far more than its brief.
//! SEE-ALSO: server/src/pi_chat_channel.rs (`readGrants`, where the session's own Native host asks), server/src/acp/claude_flagged.rs (`read_stays_inside`, `granted`), server/src/ghostex_cli/coordinator/read_grants.rs (the CLI's half).

use std::path::{Component, Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::{now_iso, read_thread, sql_error};
use crate::domain::DomainStateError;
use crate::security::Principal;

pub const SESSION_READ_GRANTS_ENDPOINT: &str = "/api/sessionReadGrants";

const METADATA_PREFIX: &str = "sessionReadGrants:";

/// The most files and folders one thread keeps; the oldest go first.
const MAX_GRANTS: usize = 12;

/// Folders that hold keys and sign-ins: a brief saved inside one hands only itself.
const SIGN_IN_FOLDERS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".config",
    ".claude",
    ".codex",
    ".password-store",
    "Keychains",
];

/// One file, or one folder with everything under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadGrant {
    pub path: PathBuf,
    pub folder: bool,
}

fn metadata_key(project_id: &str, session_id: &str) -> String {
    format!("{METADATA_PREFIX}{project_id}:{session_id}")
}

/// What `(project_id, session_id)` was handed, oldest first.
pub fn read_grants(db: &Connection, project_id: &str, session_id: &str) -> Vec<ReadGrant> {
    let raw = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [metadata_key(project_id, session_id)],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(value) = raw.and_then(|raw| serde_json::from_str::<Value>(&raw).ok()) else {
        return Vec::new();
    };
    value
        .get("grants")
        .and_then(Value::as_array)
        .map(|grants| {
            grants
                .iter()
                .filter_map(|grant| {
                    let path = PathBuf::from(grant.get("path")?.as_str()?);
                    path.is_absolute().then(|| ReadGrant {
                        path,
                        folder: grant.get("folder").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn grants_json(grants: &[ReadGrant]) -> Value {
    Value::Array(
        grants
            .iter()
            .map(|grant| json!({ "path": grant.path.to_string_lossy(), "folder": grant.folder }))
            .collect(),
    )
}

/// Whether a brief's folder may be handed with it. `home` is the user's home folder and `temp`
/// the temp folder, both resolved.
fn folder_may_be_handed(folder: &Path, home: Option<&Path>, temp: &Path) -> bool {
    let names: Vec<String> = folder
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    // `/tmp`, `/home/<user>` and the like, whatever the home folder is called on this computer.
    if names.len() < 3 {
        return false;
    }
    if home.is_some_and(|home| home.starts_with(folder)) || folder == temp {
        return false;
    }
    if names
        .iter()
        .any(|name| SIGN_IN_FOLDERS.contains(&name.as_str()))
    {
        return false;
    }
    // Never all of `agent-work`, nor one project's whole folder inside it.
    let last = names.len() - 1;
    !(names[last] == "agent-work" || names[last - 1] == "agent-work")
}

/// `/api/sessionReadGrants`: `{ op: "hand", projectId, sessionId, path }`, from a coordinator for
/// one of its own threads. Anyone else gets `{ "handed": false }`, never an error: the message
/// the file was read for is sent either way.
pub fn handle_read_grants_endpoint(
    caller: &Principal,
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    if text("op") != "hand" {
        return Err(DomainStateError::bad_request("The read grants op is hand."));
    }
    let (project_id, session_id) = (text("projectId"), text("sessionId"));
    let Principal::Session {
        project_id: caller_project,
        session_id: caller_session,
        ..
    } = caller
    else {
        return Ok(json!({ "handed": false, "why": "notACoordinator" }));
    };
    let is_its_coordinator = read_thread(db, project_id, session_id)?.is_some_and(|thread| {
        thread.coordinator_project_id == *caller_project
            && thread.coordinator_session_id == *caller_session
    });
    if !is_its_coordinator {
        return Ok(json!({ "handed": false, "why": "notItsCoordinator" }));
    }
    let raw = Path::new(text("path"));
    let file = match std::fs::canonicalize(raw) {
        Ok(file) if raw.is_absolute() && file.is_file() => file,
        _ => return Ok(json!({ "handed": false, "why": "notAFile" })),
    };
    let home = crate::resume_lookup::home_dir();
    let home = std::fs::canonicalize(&home).unwrap_or(home);
    let temp = std::env::temp_dir();
    let temp = std::fs::canonicalize(&temp).unwrap_or(temp);
    let folder = file.parent().filter(|folder| {
        folder_may_be_handed(folder, home.is_absolute().then_some(home.as_path()), &temp)
    });
    let mut grants = read_grants(db, project_id, session_id);
    let mut add = |grant: ReadGrant| {
        grants.retain(|kept| *kept != grant);
        grants.push(grant);
    };
    add(ReadGrant {
        path: file.clone(),
        folder: false,
    });
    if let Some(folder) = folder {
        add(ReadGrant {
            path: folder.to_path_buf(),
            folder: true,
        });
    }
    if grants.len() > MAX_GRANTS {
        grants.drain(..grants.len() - MAX_GRANTS);
    }
    let now = now_iso();
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![
            metadata_key(project_id, session_id),
            json!({ "grants": grants_json(&grants), "updatedAt": now }).to_string(),
            now,
        ],
    )
    .map_err(sql_error)?;
    Ok(json!({
        "handed": true,
        "file": file.to_string_lossy(),
        "folder": folder.map(|folder| folder.to_string_lossy().into_owned()),
    }))
}
