//! Remote lead links: workers running on connected computers (`--computer <name>`) linked to a
//! lead on this computer.
//!
//! Stored in SQLite `metadata` under `leadRemoteLinks.v1` (additive, zero schema migration,
//! safe on older gxservers and v11.2.1+ phones). Mirrors `coordinators/remote_threads.rs`:
//! the link lives on the lead's computer; the remote computer runs an ordinary agent session.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::records::{read_json_metadata, write_json_metadata};
use crate::coordinators::{in_write_transaction, now_iso, SessionKey};
use crate::domain::DomainStateError;
use crate::security::Principal;

const REMOTE_LEAD_LINKS_KEY: &str = "leadRemoteLinks.v1";

pub type RemoteLeadKey = (String, String, String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteLeadLink {
    pub server_id: String,
    pub project_id: String,
    pub session_id: String,
    pub lead_project_id: String,
    pub lead_session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub owed_since: Option<String>,
    #[serde(default)]
    pub observed_working: bool,
    #[serde(default)]
    pub reported_at: Option<String>,
    #[serde(default)]
    pub reported_prompt_key: Option<String>,
    #[serde(default)]
    pub reported_quiet_since: Option<i64>,
    #[serde(default)]
    pub reported_message_id: Option<String>,
    #[serde(default)]
    pub checked_activity_ms: Option<i64>,
    #[serde(default)]
    pub report_marker: Option<String>,
    #[serde(default)]
    pub last_state: String,
    pub created_at: String,
    pub updated_at: String,
}

impl RemoteLeadLink {
    pub fn remote_key(&self) -> RemoteLeadKey {
        (
            self.server_id.clone(),
            self.project_id.clone(),
            self.session_id.clone(),
        )
    }

    pub fn lead_key(&self) -> SessionKey {
        (self.lead_project_id.clone(), self.lead_session_id.clone())
    }

    pub fn state(&self) -> &str {
        let s = self.last_state.trim();
        if s.is_empty() {
            "working"
        } else {
            s
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteLeadStore {
    #[serde(default)]
    links: BTreeMap<String, RemoteLeadLink>,
}

fn map_key(server_id: &str, project_id: &str, session_id: &str) -> String {
    format!("{server_id}:{project_id}:{session_id}")
}

fn read_store(db: &Connection) -> RemoteLeadStore {
    read_json_metadata(db, REMOTE_LEAD_LINKS_KEY)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn write_store(db: &Connection, store: &RemoteLeadStore) -> Result<(), DomainStateError> {
    let value = serde_json::to_value(store).unwrap_or_else(|_| json!({}));
    write_json_metadata(db, REMOTE_LEAD_LINKS_KEY, &value)
}

pub fn list_remote_lead_links(db: &Connection) -> Vec<RemoteLeadLink> {
    let mut rows: Vec<RemoteLeadLink> = read_store(db).links.into_values().collect();
    rows.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    rows
}

pub fn has_remote_links_of_lead(
    db: &Connection,
    lead_project_id: &str,
    lead_session_id: &str,
) -> bool {
    read_store(db).links.values().any(|link| {
        link.lead_project_id == lead_project_id && link.lead_session_id == lead_session_id
    })
}

pub fn read_remote_lead_link(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<RemoteLeadLink> {
    read_store(db)
        .links
        .get(&map_key(server_id, project_id, session_id))
        .cloned()
}

pub fn write_remote_lead_link(
    db: &Connection,
    remote: &RemoteLeadKey,
    lead: &SessionKey,
    title: &str,
    owed: bool,
    report_marker: Option<&str>,
) -> Result<RemoteLeadLink, DomainStateError> {
    let now = now_iso();
    let k = map_key(&remote.0, &remote.1, &remote.2);
    let mut out = None;
    in_write_transaction(db, |db| {
        let mut store = read_store(db);
        let existing = store.links.get(&k).cloned();
        let same_lead = existing.as_ref().is_some_and(|e| e.lead_key() == *lead);
        let marker = match report_marker {
            Some("") => None,
            Some(word) => Some(word.to_string()),
            None if same_lead => existing.as_ref().and_then(|e| e.report_marker.clone()),
            None => None,
        };
        let link = RemoteLeadLink {
            server_id: remote.0.clone(),
            project_id: remote.1.clone(),
            session_id: remote.2.clone(),
            lead_project_id: lead.0.clone(),
            lead_session_id: lead.1.clone(),
            title: if !title.trim().is_empty() {
                title.trim().to_string()
            } else if same_lead {
                existing
                    .as_ref()
                    .map(|e| e.title.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            },
            owed_since: if owed {
                Some(now.clone())
            } else if same_lead {
                existing.as_ref().and_then(|e| e.owed_since.clone())
            } else {
                None
            },
            observed_working: if same_lead {
                existing.as_ref().is_some_and(|e| e.observed_working)
            } else {
                false
            },
            reported_at: if same_lead {
                existing.as_ref().and_then(|e| e.reported_at.clone())
            } else {
                None
            },
            reported_prompt_key: if same_lead {
                existing
                    .as_ref()
                    .and_then(|e| e.reported_prompt_key.clone())
            } else {
                None
            },
            reported_quiet_since: if same_lead {
                existing.as_ref().and_then(|e| e.reported_quiet_since)
            } else {
                None
            },
            reported_message_id: if same_lead {
                existing
                    .as_ref()
                    .and_then(|e| e.reported_message_id.clone())
            } else {
                None
            },
            checked_activity_ms: if same_lead {
                existing.as_ref().and_then(|e| e.checked_activity_ms)
            } else {
                None
            },
            report_marker: marker,
            last_state: if owed {
                "working".to_string()
            } else if same_lead {
                existing
                    .as_ref()
                    .map(|e| e.last_state.clone())
                    .unwrap_or_else(|| "working".to_string())
            } else {
                "idle".to_string()
            },
            created_at: existing
                .as_ref()
                .map(|e| e.created_at.clone())
                .unwrap_or_else(|| now.clone()),
            updated_at: now.clone(),
        };
        store.links.insert(k.clone(), link.clone());
        write_store(db, &store)?;
        out = Some(link);
        Ok(())
    })?;
    Ok(out.expect("written remote lead link"))
}

pub fn delete_remote_lead_link(
    db: &Connection,
    remote: &RemoteLeadKey,
) -> Result<Option<RemoteLeadLink>, DomainStateError> {
    let k = map_key(&remote.0, &remote.1, &remote.2);
    let mut removed = None;
    in_write_transaction(db, |db| {
        let mut store = read_store(db);
        removed = store.links.remove(&k);
        if removed.is_some() {
            write_store(db, &store)?;
        }
        Ok(())
    })?;
    Ok(removed)
}

pub fn delete_remote_links_of_lead(
    db: &Connection,
    lead: &SessionKey,
) -> Result<Vec<RemoteLeadLink>, DomainStateError> {
    let mut removed = Vec::new();
    in_write_transaction(db, |db| {
        let mut store = read_store(db);
        let keys: Vec<String> = store
            .links
            .iter()
            .filter(|(_, link)| link.lead_key() == *lead)
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            if let Some(link) = store.links.remove(&k) {
                removed.push(link);
            }
        }
        if !removed.is_empty() {
            write_store(db, &store)?;
        }
        Ok(())
    })?;
    Ok(removed)
}

pub fn update_remote_lead_link(
    db: &Connection,
    remote: &RemoteLeadKey,
    mutate: impl FnOnce(&mut RemoteLeadLink),
) -> Result<bool, DomainStateError> {
    let k = map_key(&remote.0, &remote.1, &remote.2);
    let mut updated = false;
    in_write_transaction(db, |db| {
        let mut store = read_store(db);
        if let Some(link) = store.links.get_mut(&k) {
            mutate(link);
            link.updated_at = now_iso();
            write_store(db, &store)?;
            updated = true;
        }
        Ok(())
    })?;
    Ok(updated)
}

/// Records that `caller` sent a turn to a remote linked worker on `server_id`, arming `owedSince`.
pub fn note_remote_lead_send(
    db: &Connection,
    caller: &Principal,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) {
    let Some(caller_key) = super::calling_session(caller) else {
        return;
    };
    let remote = (
        server_id.to_string(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let Some(link) = read_remote_lead_link(db, server_id, project_id, session_id) else {
        return;
    };
    if link.lead_key() != caller_key {
        return;
    }
    let now = now_iso();
    let _ = update_remote_lead_link(db, &remote, |entry| {
        // Always the newest message: a report on its way settles only what was owed when it left.
        entry.owed_since = Some(now);
        entry.reported_prompt_key = None;
        entry.reported_quiet_since = None;
    });
}

/// Attaches `leadRemoteLinks` onto each lead session's presentation payload and marks `isLead: true`
/// when a session leads remote workers (even if it has no local links).
pub fn insert_remote_lead_presentation_payload(db: &Connection, sessions: &mut [Value]) {
    let links = list_remote_lead_links(db);
    if links.is_empty() {
        return;
    }
    let mut by_lead: BTreeMap<SessionKey, Vec<&RemoteLeadLink>> = BTreeMap::new();
    for link in &links {
        by_lead.entry(link.lead_key()).or_default().push(link);
    }
    for session in sessions.iter_mut() {
        let (Some(pid), Some(sid)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) else {
            continue;
        };
        let key = (pid.to_string(), sid.to_string());
        let Some(remote_rows) = by_lead.get(&key) else {
            continue;
        };
        if let Some(obj) = session.as_object_mut() {
            let local_count = obj
                .get("leadLinkCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            obj.insert("isLead".to_string(), Value::Bool(true));
            obj.insert(
                "leadLinkCount".to_string(),
                json!(local_count + remote_rows.len() as u64),
            );
            let entries: Vec<Value> = remote_rows
                .iter()
                .map(|link| {
                    json!({
                        "serverId": link.server_id,
                        "projectId": link.project_id,
                        "sessionId": link.session_id,
                        "threadState": link.state(),
                    })
                })
                .collect();
            obj.insert("leadRemoteLinks".to_string(), Value::Array(entries));
        }
    }
}
