//! T3 Code (github.com/pingdotgg/t3code): a desktop app over Codex, Claude Code and other agents
//! that keeps its projects, threads and messages in SQLite at `<state>/statev2.sqlite` (older
//! installs: `state.sqlite`), with pasted pictures and files in `<state>/attachments/`.
//!
//! CDXC:ChatImport 2026-12-03 WHY:
//! A T3 Code thread runs a real Claude Code or Codex conversation, whose id T3 Code records
//! (Orchestrator V2: the provider thread's `nativeThreadRef.nativeId`; older builds:
//! `provider_session_runtime.resume_cursor_json`, `resume` for Claude and `threadId` for Codex).
//! When that agent's own transcript is still on disk the thread resumes natively and counts once
//! (the same id in Claude Code's list is the same chat); otherwise T3 Code's own copy of the
//! messages is the only history left, so it comes over read-only. The database is opened read
//! only (`open_agent_store`), so T3 Code running at the same time is never disturbed. Threads T3
//! Code made for a delegated task (`delegatedFrom`) are subagent side-threads and are skipped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde_json::Value;

/// The database and attachments folder of one T3 Code install.
pub(crate) struct T3Store {
    pub(crate) database: PathBuf,
    pub(crate) attachments: PathBuf,
    pub(crate) threads: Vec<T3Thread>,
}

#[derive(Clone, Debug)]
pub(crate) struct T3Thread {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) cwd: String,
    /// T3 Code's provider id: `claudeAgent`, `codex`, `cursor`, ...
    pub(crate) provider: String,
    /// The Claude Code or Codex conversation id behind the thread.
    pub(crate) native_id: Option<String>,
    pub(crate) created: Option<DateTime<Utc>>,
    pub(crate) updated: Option<DateTime<Utc>>,
}

/// One message, oldest first.
pub(crate) struct T3Message {
    pub(crate) role: String,
    pub(crate) text: String,
    pub(crate) created: Option<String>,
    pub(crate) attachments: Vec<T3Attachment>,
}

pub(crate) struct T3Attachment {
    pub(crate) kind: String,
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) mime_type: String,
}

impl T3Thread {
    /// The Ghostex agent that resumes this thread, for the providers Ghostex resumes.
    pub(crate) fn agent(&self) -> Option<&'static str> {
        match self.provider.as_str() {
            "claudeAgent" | "claude" | "claudeCode" => Some("claude"),
            "codex" => Some("codex"),
            _ => None,
        }
    }
}

/// The T3 Code database under the first state folder that has one.
pub(crate) fn find_database(state_dirs: &[PathBuf]) -> Option<(PathBuf, PathBuf)> {
    state_dirs.iter().find_map(|dir| {
        ["statev2.sqlite", "state.sqlite"]
            .iter()
            .map(|name| dir.join(name))
            .find(|path| path.is_file())
            .map(|database| (database, dir.join("attachments")))
    })
}

pub(crate) fn read_store(state_dirs: &[PathBuf]) -> Result<Option<T3Store>, String> {
    let Some((database, attachments)) = find_database(state_dirs) else {
        return Ok(None);
    };
    let connection = open(&database)?;
    let threads = read_threads(&connection).map_err(|error| error.to_string())?;
    Ok(Some(T3Store {
        database,
        attachments,
        threads,
    }))
}

fn open(database: &Path) -> Result<Connection, String> {
    ghostex_find::agent_store::open_agent_store(database)
        .map_err(|error| format!("{}: {error}", database.display()))
}

fn has_table(connection: &Connection, name: &str) -> bool {
    connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .is_ok()
}

fn time(text: Option<String>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text?.trim())
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

fn read_threads(connection: &Connection) -> rusqlite::Result<Vec<T3Thread>> {
    let mut projects = HashMap::new();
    if has_table(connection, "projection_projects") {
        let mut statement =
            connection.prepare("SELECT project_id, workspace_root FROM projection_projects")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        for row in rows {
            let (id, root) = row?;
            if let Some(root) = root.filter(|root| !root.trim().is_empty()) {
                projects.insert(id, root);
            }
        }
    }
    let legacy_ids = legacy_native_ids(connection)?;
    let mut threads = Vec::new();
    if has_table(connection, "orchestration_v2_projection_threads") {
        let native = v2_native_ids(connection)?;
        let mut statement = connection.prepare(
            "SELECT thread_id, project_id, title, default_provider, created_at, updated_at, \
             deleted_at, payload_json FROM orchestration_v2_projection_threads",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
            ))
        })?;
        for row in rows {
            let (id, project, title, provider, created, updated, deleted, payload) = row?;
            if deleted.is_some() {
                continue;
            }
            let payload: Value = payload
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null);
            if !payload["delegatedFrom"].is_null() {
                continue;
            }
            let worktree = payload["worktreePath"]
                .as_str()
                .filter(|path| !path.trim().is_empty())
                .map(str::to_string);
            let Some(cwd) = worktree.or_else(|| projects.get(&project).cloned()) else {
                continue;
            };
            let (v2, legacy) = (native.get(&id).cloned(), legacy_ids.get(&id).cloned());
            let native_provider = v2
                .as_ref()
                .or(legacy.as_ref())
                .map(|(provider, _)| provider.clone());
            let native_id = v2
                .and_then(|(_, native)| native)
                .or_else(|| legacy.and_then(|(_, native)| native));
            threads.push(T3Thread {
                native_id,
                provider: native_provider.unwrap_or(provider),
                id,
                title,
                cwd,
                created: time(created),
                updated: time(updated),
            });
        }
        return Ok(threads);
    }
    if !has_table(connection, "projection_threads") {
        return Ok(threads);
    }
    let mut statement = connection.prepare(
        "SELECT thread_id, project_id, title, worktree_path, created_at, updated_at, deleted_at \
         FROM projection_threads",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, Option<String>>(6)?,
        ))
    })?;
    for row in rows {
        let (id, project, title, worktree, created, updated, deleted) = row?;
        if deleted.is_some() {
            continue;
        }
        let Some(cwd) = worktree
            .filter(|path| !path.trim().is_empty())
            .or_else(|| projects.get(&project).cloned())
        else {
            continue;
        };
        let (provider, native_id) = legacy_ids
            .get(&id)
            .cloned()
            .unwrap_or_else(|| ("unknown".to_string(), None));
        threads.push(T3Thread {
            id,
            title,
            cwd,
            provider,
            native_id,
            created: time(created),
            updated: time(updated),
        });
    }
    Ok(threads)
}

type NativeIds = HashMap<String, (String, Option<String>)>;

/// Orchestrator V2: each app thread's provider threads; the one with the latest run wins.
fn v2_native_ids(connection: &Connection) -> rusqlite::Result<NativeIds> {
    let mut found: HashMap<String, (i64, String, Option<String>)> = HashMap::new();
    if !has_table(connection, "orchestration_v2_projection_provider_threads") {
        return Ok(HashMap::new());
    }
    let mut statement = connection.prepare(
        "SELECT thread_id, provider, last_run_ordinal, payload_json \
         FROM orchestration_v2_projection_provider_threads WHERE thread_id IS NOT NULL",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<i64>>(2)?,
            row.get::<_, Option<String>>(3)?,
        ))
    })?;
    for row in rows {
        let (thread, provider, ordinal, payload) = row?;
        let payload: Value = payload
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null);
        let native = payload
            .pointer("/nativeThreadRef/nativeId")
            .and_then(Value::as_str)
            .map(|id| id.trim().to_lowercase())
            .filter(|id| !id.is_empty());
        let ordinal = ordinal.unwrap_or(0);
        if found
            .get(&thread)
            // A row naming its conversation beats one that does not (a run that never started),
            // then the latest run wins.
            .is_none_or(|(best, _, best_native)| {
                (native.is_some(), ordinal) > (best_native.is_some(), *best)
            })
        {
            found.insert(thread, (ordinal, provider, native));
        }
    }
    Ok(found
        .into_iter()
        .map(|(thread, (_, provider, native))| (thread, (provider, native)))
        .collect())
}

/// Older builds: `provider_session_runtime.resume_cursor_json`.
fn legacy_native_ids(connection: &Connection) -> rusqlite::Result<NativeIds> {
    let mut found = HashMap::new();
    if !has_table(connection, "provider_session_runtime") {
        return Ok(found);
    }
    let mut statement = connection.prepare(
        "SELECT thread_id, provider_name, resume_cursor_json FROM provider_session_runtime",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;
    for row in rows {
        let (thread, provider, cursor) = row?;
        let cursor: Value = cursor
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null);
        let native = ["resume", "threadId", "sessionId"]
            .iter()
            .find_map(|key| cursor.get(*key).and_then(Value::as_str))
            .map(|id| id.trim().to_lowercase())
            .filter(|id| !id.is_empty());
        found.insert(thread, (provider, native));
    }
    Ok(found)
}

/// The thread's messages, oldest first, from whichever table holds them.
pub(crate) fn read_messages(database: &Path, thread_id: &str) -> Result<Vec<T3Message>, String> {
    let connection = open(database)?;
    let read = || -> rusqlite::Result<Vec<T3Message>> {
        let mut messages = Vec::new();
        if has_table(&connection, "orchestration_v2_projection_messages") {
            let mut statement = connection.prepare(
                "SELECT role, created_at, payload_json FROM orchestration_v2_projection_messages \
                 WHERE thread_id = ?1 ORDER BY created_at, message_id",
            )?;
            let rows = statement.query_map([thread_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            for row in rows {
                let (role, created, payload) = row?;
                let payload: Value = payload
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or(Value::Null);
                messages.push(T3Message {
                    role,
                    text: payload["text"].as_str().unwrap_or_default().to_string(),
                    created,
                    attachments: attachments(&payload["attachments"]),
                });
            }
        }
        if messages.is_empty() && has_table(&connection, "projection_thread_messages") {
            let attachments_column = connection
                .prepare("SELECT attachments_json FROM projection_thread_messages LIMIT 0")
                .is_ok();
            let query = if attachments_column {
                "SELECT role, created_at, text, attachments_json FROM projection_thread_messages \
                 WHERE thread_id = ?1 ORDER BY created_at, message_id"
            } else {
                "SELECT role, created_at, text, NULL FROM projection_thread_messages \
                 WHERE thread_id = ?1 ORDER BY created_at, message_id"
            };
            let mut statement = connection.prepare(query)?;
            let rows = statement.query_map([thread_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?;
            for row in rows {
                let (role, created, text, attachments_json) = row?;
                let list: Value = attachments_json
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or(Value::Null);
                messages.push(T3Message {
                    role,
                    text: text.unwrap_or_default(),
                    created,
                    attachments: attachments(&list),
                });
            }
        }
        Ok(messages)
    };
    read().map_err(|error| error.to_string())
}

fn attachments(list: &Value) -> Vec<T3Attachment> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_string);
            Some(T3Attachment {
                kind: text("type")?,
                id: text("id")?,
                name: text("name").unwrap_or_default(),
                mime_type: text("mimeType").unwrap_or_default(),
            })
        })
        .collect()
}

/// The file T3 Code keeps an attachment in: `<id><extension>` in its attachments folder
/// (`attachmentRelativePath` in T3 Code's attachmentStore.ts).
pub(crate) fn attachment_file(folder: &Path, attachment: &T3Attachment) -> Option<PathBuf> {
    // Ids are T3 Code's own (`<thread>-<uuid>`); anything that could leave the folder is refused.
    if attachment.id.is_empty()
        || attachment
            .id
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    {
        return None;
    }
    let from_name = Path::new(&attachment.name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase());
    let from_mime = match attachment.mime_type.to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/bmp" => Some("bmp"),
        "image/svg+xml" => Some("svg"),
        _ => None,
    }
    .map(str::to_string);
    let mut candidates: Vec<String> = from_mime.into_iter().chain(from_name).collect();
    candidates.extend(["png", "jpg", "jpeg", "gif", "webp", "bin"].map(str::to_string));
    candidates
        .iter()
        .map(|ext| folder.join(format!("{}.{ext}", attachment.id)))
        .find(|path| path.is_file())
}
