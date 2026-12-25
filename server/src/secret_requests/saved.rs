//! What each saved secret is for: `ghostex secret list`, `about` and `describe`. The words are kept
//! in the file's keep record; the value is never read here.
//!
//! CDXC:Secrets 2026-12-25 DECISION:
//! User: "and also fix the issue that we don't know what a secret that was saved is for pls". A saved file keeps the label and the reason from its card, the chat that asked and when, for as long as the file exists; a secret attached in the chat box keeps the name it was given. A file saved before this shows the label of its card when the chat's line about it still says so (same moment), else nothing until someone names it (`describe`). That guess is only a name to show: it never says whose file it is, so it gives no chat the path or the right to rename it.
//!
//! CDXC:Secrets 2026-12-25 WHY:
//! Every session may read what the saved secrets are for, but learns a file's path only when the 2026-12-22 reuse rule would hand it that file (its own, or its coordinator's in the same project), so the 2026-11-08 rule that nobody else collects a saved answer still holds. Whoever already has a path may ask what it is.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::api::resolve_forwarded_target;
use super::store::{self, KeepRecord};
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

pub(super) const LIST_ENDPOINT: &str = "/api/listSavedSecrets";
pub(super) const DESCRIBE_ENDPOINT: &str = "/api/describeSavedSecret";
/// A file and its chat line are written one after the other when the user answers.
const SAME_MOMENT_MS: i64 = 2_000;

/// What a saved secret is for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct About {
    pub(crate) label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) reason: String,
    /// The chat that asked for it, or that it was attached in.
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) saved_at_ms: i64,
}

/// `<id>.keep` as it is on disk. An older gxserver reads the keep part and leaves the rest alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedRecord {
    #[serde(flatten)]
    pub(crate) kept: KeepRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) about: Option<About>,
}

/// The labels of saved cards and when they were answered (table `session_secret_lines`).
fn card_lines(db: &Connection) -> Vec<About> {
    let Ok(mut statement) = db.prepare(
        "SELECT label, projectId, sessionId, atMs FROM session_secret_lines WHERE outcome = 'saved'",
    ) else {
        return Vec::new();
    };
    statement
        .query_map([], |row| {
            Ok(About {
                label: row.get(0)?,
                project_id: row.get(1)?,
                session_id: row.get(2)?,
                saved_at_ms: row.get(3)?,
                ..Default::default()
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// The ids of the saved files.
fn saved_ids(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| store::is_request_id(name))
        .collect()
}

/// What the chat lines say about files whose own record says nothing, by id. A line speaks only for
/// the file written closest to it: a wrong name is worse than none.
fn from_lines(db: &Connection, dir: &Path) -> HashMap<String, About> {
    let files: Vec<(String, i64)> = saved_ids(dir)
        .into_iter()
        .map(|id| {
            let written = store::written_at_ms(&dir.join(&id));
            (id, written)
        })
        .collect();
    card_lines(db)
        .into_iter()
        .filter_map(|line| {
            let away = |written: i64| (line.saved_at_ms - written).abs();
            let (id, written) = files.iter().min_by_key(|(_, written)| away(*written))?;
            (away(*written) < SAME_MOMENT_MS).then(|| (id.clone(), line))
        })
        .collect()
}

/// The saved file `path` names, when it is one of Ghostex's.
fn id_of(paths: &crate::paths::GxserverPaths, path: &str) -> Result<String, DomainStateError> {
    let path = Path::new(path.trim());
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|id| store::is_request_id(id))
        .filter(|id| {
            let ours = store::files_dir(paths);
            ours.join(id).is_file() && path.parent() == Some(ours.as_path())
        })
        .map(str::to_string)
        .ok_or_else(|| {
            DomainStateError::not_found("That isn't a secret Ghostex saved, or it was deleted.")
        })
}

/// `{ secrets: [{ label, reason, savedAtMs, expiresAtMs, chat, file? }] }`, newest first; with
/// `file`, only that one.
pub(super) fn list(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let dir = store::files_dir(&state.paths);
    store::sweep_expired_files(&dir);
    let only = params
        .get("file")
        .and_then(Value::as_str)
        .map(|file| id_of(&state.paths, file))
        .transpose()?;
    let ids: Vec<String> = match &only {
        Some(id) => vec![id.clone()],
        None => saved_ids(&dir),
    };
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let lines = from_lines(&db, &dir);
    // The chats whose saved answers this caller may have again (`store::reusable_save`).
    let (yours, own_chats) = match caller {
        Principal::Session {
            project_id,
            session_id,
            ..
        } => {
            let mut chats = vec![(project_id.clone(), session_id.clone())];
            chats.extend(
                resolve_forwarded_target(
                    &state.paths,
                    &state.metadata.server_id,
                    project_id,
                    session_id,
                )
                .filter(|target| target.coordinator_project_id == *project_id)
                .map(|target| (target.coordinator_project_id, target.coordinator_session_id)),
            );
            (false, chats)
        }
        caller => (caller.is_users_own_caller(), Vec::new()),
    };
    let mut secrets: Vec<Value> = ids
        .iter()
        .map(|id| {
            let record = store::read_saved_record(&dir, id);
            let written = store::written_at_ms(&dir.join(id));
            let known = record.as_ref().and_then(|record| record.about.clone());
            let theirs = known.as_ref().is_some_and(|about| {
                own_chats.iter().any(|(project, session)| {
                    *project == about.project_id && *session == about.session_id
                })
            });
            let about = known.or_else(|| lines.get(id).cloned()).unwrap_or_default();
            let chat = repository
                .get_session(&about.project_id, &about.session_id)
                .ok()
                .flatten()
                .map(|session| crate::coordinators::session_title_of(&session));
            let mut row = json!({
                "label": about.label,
                "reason": about.reason,
                "chat": chat,
                "savedAtMs": if about.saved_at_ms > 0 { about.saved_at_ms } else { written },
                "expiresAtMs": record.and_then(|record| record.kept.expires_at_ms),
            });
            if yours || theirs || only.is_some() {
                row["file"] = json!(dir.join(id).to_string_lossy());
            }
            row
        })
        .collect();
    secrets.sort_by_key(|row| std::cmp::Reverse(row["savedAtMs"].as_i64()));
    Ok(json!({ "secrets": secrets }))
}

/// Says what a saved file is for. A session names only one that has no name, or its own.
pub(super) fn describe(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let dir = store::files_dir(&state.paths);
    let id = id_of(&state.paths, text("file"))?;
    let (label, reason) = store::clean_about(text("label"), text("reason"));
    if label.is_empty() {
        return Err(DomainStateError::bad_request(
            "Say what it is with --label, e.g. --label \"Cloudflare API token\".",
        ));
    }
    let mut record = store::read_saved_record(&dir, &id).ok_or_else(|| {
        DomainStateError::bad_request("This secret is from an older Ghostex and is deleted soon.")
    })?;
    let had = record
        .about
        .take()
        .or_else(|| {
            let db = open_gxserver_database(&state.paths).ok()?;
            let line = from_lines(&db, &dir).remove(&id)?;
            Some(About {
                project_id: String::new(),
                session_id: String::new(),
                ..line
            })
        })
        .unwrap_or_default();
    let own = matches!(caller, Principal::Session { project_id, session_id, .. }
        if *project_id == had.project_id && *session_id == had.session_id);
    if !had.label.is_empty() && !own && !caller.is_users_own_caller() {
        return Err(DomainStateError::bad_request(format!(
            "This one already has a name: {}. Only the chat that asked for it, or the user, changes it.",
            had.label
        )));
    }
    let saved_at_ms = if had.saved_at_ms > 0 {
        had.saved_at_ms
    } else {
        store::written_at_ms(&dir.join(&id))
    };
    record.about = Some(About {
        label: label.clone(),
        reason: if reason.is_empty() {
            had.reason
        } else {
            reason
        },
        saved_at_ms,
        ..had
    });
    store::write_saved_record(&dir, &id, &record)
        .map_err(|_| DomainStateError::corrupt_state("Could not save the name. Try again."))?;
    Ok(json!({ "label": label }))
}
