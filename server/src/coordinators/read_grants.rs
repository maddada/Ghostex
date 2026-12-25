//! What a coordinator handed one of its threads to read: the file its brief came from, and that
//! file's folder.
//!
//! CDXC:NativeApprovals 2026-11-29 DECISION:
//! User, after Native Claude chats started asking before a read outside the project (acp/claude_flagged.rs): "a Native Claude thread (read-only or below Full) must not get a card for reading its own brief and scratch folder under ~/.local/share/agent-work/... that Ghostex or its coordinator gave it. Make the folders Ghostex itself hands a session (its brief or body file's folder, attachment folders it already approves) read without a card, scoped to reads only and to that session, never a general agent-work allow." So `ghostex coordinator start-thread --body-file <file>` and a coordinator's `ghostex agents send <its thread> --body-file <file>` hand that thread the file and its folder, and a Native Claude chat reads inside them without a card.
//! WHY only a coordinator to its own thread: gxserver knows that caller by its session token (the CLI in the user's own terminal shares one token with every agent that dropped its variables, `Principal::LocalAgent`), and a thread's coordinator already writes its task. A session can never hand itself a folder, and one session's grant is read by no other.
//! CDXC:NativeApprovals 2026-11-30 WHY (security review of PR #880, supersedes the list of folder names that were left out): the folder is handed only where a brief belongs, and everywhere else the file alone: a job's folder inside `agent-work` (`agent-work/<project>/<job>` or deeper, never all of `agent-work` or one project's top), a folder inside the thread's own project, or a folder at least two levels inside a temp folder (the top of `/tmp/claude-<uid>` holds every chat's scratch files). The first list refused a few names (`.ssh`, `.config`) and so handed `~/.local/share`, a browser profile or `~/Documents` whole. Each grant also names the coordinator that gave it and counts only while that session is still the thread's coordinator; the record goes when the thread is unlinked or its session removed, so a thread that changes hands does not keep the old folders. The stored path is the resolved one and is compared as stored (acp/driver_claude/messages.rs `handed_read`), so a folder later replaced by a link stops matching.
//! SEE-ALSO: server/src/pi_chat_channel.rs (`readGrants`, where the session's own Native host asks), server/src/acp/claude_flagged.rs (`read_stays_inside`), server/src/ghostex_cli/coordinator/read_grants.rs (the CLI's half), server/src/coordinators/endpoint.rs (unlink), server/src/server/session_remove.rs.

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::{now_iso, read_thread, sql_error};
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;

pub const SESSION_READ_GRANTS_ENDPOINT: &str = "/api/sessionReadGrants";

const METADATA_PREFIX: &str = "sessionReadGrants:";

/// The most files and folders one thread keeps; the oldest go first.
const MAX_GRANTS: usize = 12;

/// One file, or one folder with everything under it, and the coordinator that handed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadGrant {
    pub path: PathBuf,
    pub folder: bool,
    pub coordinator: (String, String),
}

fn metadata_key(project_id: &str, session_id: &str) -> String {
    format!("{METADATA_PREFIX}{project_id}:{session_id}")
}

/// Every grant stored for `(project_id, session_id)`, oldest first, whoever handed it.
fn stored_grants(db: &Connection, project_id: &str, session_id: &str) -> Vec<ReadGrant> {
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
                    let coordinator = (
                        grant.get("coordinatorProjectId")?.as_str()?.to_string(),
                        grant.get("coordinatorSessionId")?.as_str()?.to_string(),
                    );
                    path.is_absolute().then(|| ReadGrant {
                        path,
                        folder: grant.get("folder").and_then(Value::as_bool) == Some(true),
                        coordinator,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What `(project_id, session_id)` may read now: the grants of the session that is its
/// coordinator today. None for a session that is no one's thread.
pub fn read_grants(db: &Connection, project_id: &str, session_id: &str) -> Vec<ReadGrant> {
    let Some(thread) = read_thread(db, project_id, session_id).ok().flatten() else {
        return Vec::new();
    };
    stored_grants(db, project_id, session_id)
        .into_iter()
        .filter(|grant| {
            grant.coordinator.0 == thread.coordinator_project_id
                && grant.coordinator.1 == thread.coordinator_session_id
        })
        .collect()
}

/// Forgets what `(project_id, session_id)` was handed: it was unlinked, resolved, or removed.
pub fn clear_read_grants(db: &Connection, project_id: &str, session_id: &str) {
    let _ = db.execute(
        "DELETE FROM metadata WHERE key = ?1",
        [metadata_key(project_id, session_id)],
    );
}

/// Removes stale `sessionReadGrants:*` metadata rows: sessions that no longer exist or are
/// stopped, threads already marked resolved, or grants untouched past `max_age_days` whose session
/// is not currently working (Q1131).
pub fn prune_stale_read_grants(db: &Connection, max_age_days: i64) -> usize {
    let Ok(mut stmt) =
        db.prepare("SELECT key, value FROM metadata WHERE key LIKE 'sessionReadGrants:%'")
    else {
        return 0;
    };
    let rows: Vec<(String, String)> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .ok()
        .map(|it| it.flatten().collect())
        .unwrap_or_default();
    let cutoff = chrono::Utc::now() - chrono::Duration::days(max_age_days.max(1));
    let mut removed = 0usize;
    for (key, raw_val) in rows {
        let rest = key.strip_prefix(METADATA_PREFIX).unwrap_or_default();
        let Some((pid, sid)) = rest.split_once(':') else {
            continue;
        };
        let thread = read_thread(db, pid, sid).ok().flatten();
        let thread_resolved = thread.as_ref().is_some_and(|t| t.is_resolved());
        let session_state: Option<(String, String)> = db
            .query_row(
                "SELECT lifecycleState, runtimeSettingsJson FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
                params![pid, sid],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        let should_delete = match session_state {
            None => true,
            Some((lifecycle, runtime_json)) => {
                if lifecycle == "stopped" || thread_resolved {
                    true
                } else {
                    let is_working = serde_json::from_str::<Value>(&runtime_json)
                        .ok()
                        .and_then(|v| {
                            v.pointer("/agentActivity/state")
                                .and_then(Value::as_str)
                                .map(|s| s == "working")
                        })
                        .unwrap_or(false);
                    if is_working {
                        false
                    } else {
                        serde_json::from_str::<Value>(&raw_val)
                            .ok()
                            .and_then(|v| {
                                v.get("updatedAt")
                                    .and_then(Value::as_str)
                                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                            })
                            .is_some_and(|updated| updated.with_timezone(&chrono::Utc) < cutoff)
                    }
                }
            }
        };
        if should_delete
            && db
                .execute("DELETE FROM metadata WHERE key = ?1", [&key])
                .is_ok()
        {
            removed += 1;
        }
    }
    removed
}

pub fn grants_json(grants: &[ReadGrant]) -> Value {
    Value::Array(
        grants
            .iter()
            .map(|grant| json!({ "path": grant.path.to_string_lossy(), "folder": grant.folder }))
            .collect(),
    )
}

fn resolved(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

/// Whether `folder` is at least `levels` folders inside `root`.
fn inside(folder: &Path, root: &Path, levels: usize) -> bool {
    folder
        .strip_prefix(root)
        .is_ok_and(|rest| rest.components().count() >= levels)
}

/// Whether a brief's folder may be handed with it: only a job's folder inside `agent-work`, a
/// folder inside the thread's own project, or a folder two levels inside a temp folder. All paths
/// resolved.
fn folder_may_be_handed(
    folder: &Path,
    agent_work: &[PathBuf],
    temp: &[PathBuf],
    project: Option<&Path>,
) -> bool {
    // Never all of `agent-work` nor one project's top inside it, wherever it is.
    if agent_work
        .iter()
        .any(|root| folder == root || folder.parent() == Some(root.as_path()))
    {
        return false;
    }
    agent_work.iter().any(|root| inside(folder, root, 2))
        || temp.iter().any(|root| inside(folder, root, 2))
        || project.is_some_and(|project| inside(folder, project, 0))
}

/// Where `agent-work` is on this computer: under the data folder agents are told to use.
fn agent_work_roots() -> Vec<PathBuf> {
    let home = crate::resume_lookup::home_dir();
    let mut roots = Vec::new();
    if home.is_absolute() {
        roots.push(resolved(home.join(".local/share/agent-work")));
    }
    if let Some(data) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|data| data.is_absolute())
    {
        let root = resolved(data.join("agent-work"));
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

fn temp_roots() -> Vec<PathBuf> {
    let mut roots = vec![resolved(std::env::temp_dir())];
    for root in ["/tmp", "/private/tmp"] {
        let root = resolved(PathBuf::from(root));
        if root.is_dir() && !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

/// `/api/sessionReadGrants`: `{ op: "hand", projectId, sessionId, path }`, from a coordinator for
/// one of its own threads. Anyone else gets `{ "handed": false }`, never an error: the message
/// the file was read for is sent either way.
pub fn handle_read_grants_endpoint(
    caller: &Principal,
    repository: &DomainRepository<'_>,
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
    let project = repository
        .get_project(project_id)
        .ok()
        .flatten()
        .and_then(|project| {
            project
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(|path| resolved(PathBuf::from(path)))
        })
        .filter(|path| path.is_absolute() && path.parent().is_some())
        // A project that is the home folder (or above it) would make every folder "its own".
        .filter(|path| {
            let home = resolved(crate::resume_lookup::home_dir());
            !home.starts_with(path)
        });
    let folder = file.parent().filter(|folder| {
        folder_may_be_handed(
            folder,
            &agent_work_roots(),
            &temp_roots(),
            project.as_deref(),
        )
    });
    let coordinator = (caller_project.clone(), caller_session.clone());
    // A thread that changed hands starts again with its new coordinator's files.
    let mut grants: Vec<ReadGrant> = stored_grants(db, project_id, session_id)
        .into_iter()
        .filter(|grant| grant.coordinator == coordinator)
        .collect();
    let mut add = |grant: ReadGrant| {
        grants.retain(|kept| *kept != grant);
        grants.push(grant);
    };
    add(ReadGrant {
        path: file.clone(),
        folder: false,
        coordinator: coordinator.clone(),
    });
    if let Some(folder) = folder {
        add(ReadGrant {
            path: folder.to_path_buf(),
            folder: true,
            coordinator: coordinator.clone(),
        });
    }
    if grants.len() > MAX_GRANTS {
        grants.drain(..grants.len() - MAX_GRANTS);
    }
    let stored: Vec<Value> = grants
        .iter()
        .map(|grant| {
            json!({
                "path": grant.path.to_string_lossy(),
                "folder": grant.folder,
                "coordinatorProjectId": grant.coordinator.0,
                "coordinatorSessionId": grant.coordinator.1,
            })
        })
        .collect();
    let now = now_iso();
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![
            metadata_key(project_id, session_id),
            json!({ "grants": stored, "updatedAt": now }).to_string(),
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
