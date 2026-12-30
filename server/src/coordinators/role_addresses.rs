//! Stable role addresses and verified successor routing for coordinators, Chiefs, and GBots
//! (GitHub #1604).
//!
//! CDXC:Coordinators 2026-12-13 WHY:
//! GitHub #1604 reported that replacing a project lead, upgrading v1->v2, or rotating a GBot chat
//! changed its session address, forcing Chiefs to rewrite team instructions, bot configs, and
//! scripts while late messages and reports woke closed or backup copies. A role address (`role:...`)
//! stays constant across swaps and updates only when the successor is verified ready; late sends
//! and reports to a retired owner resolve through `resolve_verified_successor` instead of waking
//! the closed copy.

use std::collections::HashSet;
use std::sync::Arc;

use axum::http::StatusCode;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::records::{now_iso, read_coordinator, SessionKey};
use super::v2_rollout::{is_v1_silenced, read_store as read_rollout_store};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::presentation::effective_lifecycle_state;
use crate::protocol::rpc_success;
use crate::security::{Principal, SessionRole};
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

pub const ROLE_ADDRESSES_ENDPOINT: &str = "/api/roleAddresses";

/// One retired target recorded on a role address for auditability and late-message forwarding.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreviousRoleTarget {
    pub server_id: String,
    pub project_id: String,
    pub session_id: String,
    pub global_ref: String,
    pub retired_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_id: Option<String>,
}

/// Advisory policy attached to a stable role address.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RolePolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_compactions: Option<u32>,
    #[serde(default)]
    pub quiet_handoff: bool,
}

/// One persisted row in `role_addresses`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleAddressRecord {
    pub role_id: String,
    pub scope: String,
    pub scope_id: String,
    pub slug: String,
    pub display_name: String,
    pub role_kind: String,
    pub target_server_id: String,
    pub target_project_id: String,
    pub target_session_id: String,
    pub target_global_ref: String,
    pub previous_targets: Vec<PreviousRoleTarget>,
    pub policy: RolePolicy,
    pub version: i64,
    pub created_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl RoleAddressRecord {
    pub fn canonical_address(&self) -> String {
        if self.scope == "chief" && self.slug == "chief" {
            "role:chief".to_string()
        } else {
            format!("role:{}:{}:{}", self.scope, self.scope_id, self.slug)
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "roleId": self.role_id,
            "address": self.canonical_address(),
            "scope": self.scope,
            "scopeId": self.scope_id,
            "slug": self.slug,
            "displayName": self.display_name,
            "roleKind": self.role_kind,
            "targetServerId": self.target_server_id,
            "targetProjectId": self.target_project_id,
            "targetSessionId": self.target_session_id,
            "targetGlobalRef": self.target_global_ref,
            "previousTargets": self.previous_targets,
            "policy": self.policy,
            "version": self.version,
            "createdBy": self.created_by,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at,
        })
    }
}

/// Verified open successor discovered for a retired/handed-off session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedSuccessor {
    pub server_id: String,
    pub project_id: String,
    pub session_id: String,
    pub global_ref: String,
    pub same_server: bool,
    pub reason: String,
    pub handoff_id: Option<String>,
    pub role_address: Option<String>,
}

fn sql_error(err: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite role address error: {err}"),
    }
}

fn forbidden(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: message.into(),
    }
}

pub fn slugify_role(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let mut slug: String = out.chars().take(64).collect();
    while slug.ends_with('-') {
        slug.pop();
    }
    slug
}

pub fn is_role_address_ref(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() > 5 && trimmed[..5].eq_ignore_ascii_case("role:")
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<RoleAddressRecord> {
    let prev_json: String = row.get(10)?;
    let policy_json: String = row.get(11)?;
    Ok(RoleAddressRecord {
        role_id: row.get(0)?,
        scope: row.get(1)?,
        scope_id: row.get(2)?,
        slug: row.get(3)?,
        display_name: row.get(4)?,
        role_kind: row.get(5)?,
        target_server_id: row.get(6)?,
        target_project_id: row.get(7)?,
        target_session_id: row.get(8)?,
        target_global_ref: row.get(9)?,
        previous_targets: serde_json::from_str(&prev_json).unwrap_or_default(),
        policy: serde_json::from_str(&policy_json).unwrap_or_default(),
        version: row.get(12)?,
        created_by: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

pub fn read_role_by_id(
    db: &Connection,
    role_id: &str,
) -> Result<Option<RoleAddressRecord>, DomainStateError> {
    db.query_row(
        "SELECT roleId, scope, scopeId, slug, displayName, roleKind, \
                targetServerId, targetProjectId, targetSessionId, targetGlobalRef, \
                previousTargetsJson, policyJson, version, createdBy, createdAt, updatedAt \
         FROM role_addresses WHERE roleId = ?1",
        params![role_id],
        row_to_record,
    )
    .optional()
    .map_err(sql_error)
}

pub fn read_role_by_scope_slug(
    db: &Connection,
    scope: &str,
    scope_id: &str,
    slug: &str,
) -> Result<Option<RoleAddressRecord>, DomainStateError> {
    db.query_row(
        "SELECT roleId, scope, scopeId, slug, displayName, roleKind, \
                targetServerId, targetProjectId, targetSessionId, targetGlobalRef, \
                previousTargetsJson, policyJson, version, createdBy, createdAt, updatedAt \
         FROM role_addresses WHERE scope = ?1 AND scopeId = ?2 AND slug = ?3",
        params![scope, scope_id, slug],
        row_to_record,
    )
    .optional()
    .map_err(sql_error)
}

pub fn list_role_addresses(
    db: &Connection,
    scope_filter: Option<&str>,
    scope_id_filter: Option<&str>,
    role_kind_filter: Option<&str>,
) -> Result<Vec<RoleAddressRecord>, DomainStateError> {
    let mut stmt = db
        .prepare(
            "SELECT roleId, scope, scopeId, slug, displayName, roleKind, \
                    targetServerId, targetProjectId, targetSessionId, targetGlobalRef, \
                    previousTargetsJson, policyJson, version, createdBy, createdAt, updatedAt \
             FROM role_addresses ORDER BY scope, scopeId, slug",
        )
        .map_err(sql_error)?;
    let rows = stmt.query_map([], row_to_record).map_err(sql_error)?;
    let mut out = Vec::new();
    for row in rows {
        let rec = row.map_err(sql_error)?;
        if let Some(s) = scope_filter {
            if rec.scope != s {
                continue;
            }
        }
        if let Some(sid) = scope_id_filter {
            if rec.scope_id != sid {
                continue;
            }
        }
        if let Some(kind) = role_kind_filter {
            if rec.role_kind != kind {
                continue;
            }
        }
        out.push(rec);
    }
    Ok(out)
}

pub fn roles_pointing_at_target(
    db: &Connection,
    key: &SessionKey,
) -> Result<Vec<RoleAddressRecord>, DomainStateError> {
    let mut stmt = db
        .prepare(
            "SELECT roleId, scope, scopeId, slug, displayName, roleKind, \
                    targetServerId, targetProjectId, targetSessionId, targetGlobalRef, \
                    previousTargetsJson, policyJson, version, createdBy, createdAt, updatedAt \
             FROM role_addresses WHERE targetProjectId = ?1 AND targetSessionId = ?2 \
             ORDER BY updatedAt DESC",
        )
        .map_err(sql_error)?;
    let rows = stmt
        .query_map(params![key.0, key.1], row_to_record)
        .map_err(sql_error)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(sql_error)?);
    }
    Ok(out)
}

pub fn role_policy_max_compactions_for_target(db: &Connection, key: &SessionKey) -> Option<u32> {
    roles_pointing_at_target(db, key)
        .ok()?
        .into_iter()
        .find_map(|r| r.policy.max_compactions.filter(|v| *v > 0))
}

fn write_role_record(db: &Connection, record: &RoleAddressRecord) -> Result<(), DomainStateError> {
    let prev_json = serde_json::to_string(&record.previous_targets).unwrap_or_else(|_| "[]".into());
    let policy_json = serde_json::to_string(&record.policy).unwrap_or_else(|_| "{}".into());
    db.execute(
        "INSERT INTO role_addresses ( \
            roleId, scope, scopeId, slug, displayName, roleKind, \
            targetServerId, targetProjectId, targetSessionId, targetGlobalRef, \
            previousTargetsJson, policyJson, version, createdBy, createdAt, updatedAt \
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
         ON CONFLICT(roleId) DO UPDATE SET \
            displayName = excluded.displayName, \
            roleKind = excluded.roleKind, \
            targetServerId = excluded.targetServerId, \
            targetProjectId = excluded.targetProjectId, \
            targetSessionId = excluded.targetSessionId, \
            targetGlobalRef = excluded.targetGlobalRef, \
            previousTargetsJson = excluded.previousTargetsJson, \
            policyJson = excluded.policyJson, \
            version = excluded.version, \
            updatedAt = excluded.updatedAt",
        params![
            record.role_id,
            record.scope,
            record.scope_id,
            record.slug,
            record.display_name,
            record.role_kind,
            record.target_server_id,
            record.target_project_id,
            record.target_session_id,
            record.target_global_ref,
            prev_json,
            policy_json,
            record.version,
            record.created_by,
            record.created_at,
            record.updated_at,
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

// A caller can retry a hold by role after cutover. Keep the same request key
// on either side. Do not copy private response data, or replay an uncertain attempt.
fn carry_send_receipts(
    db: &Connection,
    old: &SessionKey,
    new: &SessionKey,
) -> Result<(), DomainStateError> {
    db.execute("INSERT INTO session_chat_send_requests
        (projectId,sessionId,sendRequestId,endpoint,state,needles,response,createdAtMs,updatedAtMs)
        SELECT ?3,?4,sendRequestId,endpoint,state,'[]',CASE WHEN state='sent' THEN json_object('sent',json('true')) END,createdAtMs,updatedAtMs
        FROM session_chat_send_requests WHERE projectId=?1 AND sessionId=?2 AND state IN ('sent','sending')
        AND endpoint IN ('/api/sendSessionChatMessage','/api/queueSessionChatPrompt','queuedPromptDelivery')
        ON CONFLICT(projectId,sessionId,sendRequestId) DO NOTHING",
        params![old.0,old.1,new.0,new.1]).map_err(sql_error)?;
    Ok(())
}

fn is_placeholder_coordinator_title(title: &str) -> bool {
    let lower = title.trim().to_ascii_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "coordinator"
                | "new coordinator"
                | "new session"
                | "untitled"
                | "session"
                | "claude session"
                | "codex session"
                | "antigravity session"
                | "opencode session"
                | "copilot session"
                | "grok session"
        )
}

/// Best-effort auto-registration of a lightweight project-scoped role alias
/// (`role:project:<projectId>:<slug>`) for a newly created or promoted named coordinator when it
/// does not already hold a role address and its title slug is free in that project
/// (CDXC:Coordinators 2026-12-27 Q1135 RT-6). Never overwrites existing slugs or fails creation.
pub fn ensure_default_coordinator_role_address(
    db: &Connection,
    server_id: &str,
    key: &SessionKey,
    title: &str,
) -> Result<Option<RoleAddressRecord>, DomainStateError> {
    let clean_title = title.trim();
    if server_id.trim().is_empty()
        || key.0.trim().is_empty()
        || key.1.trim().is_empty()
        || is_placeholder_coordinator_title(clean_title)
    {
        return Ok(None);
    }
    if !roles_pointing_at_target(db, key)?.is_empty() {
        return Ok(None);
    }
    let slug = slugify_role(clean_title);
    if slug.is_empty() {
        return Ok(None);
    }
    if read_role_by_scope_slug(db, "project", &key.0, &slug)?.is_some() {
        return Ok(None);
    }
    let now = now_iso();
    let record = RoleAddressRecord {
        role_id: Uuid::new_v4().to_string(),
        scope: "project".to_string(),
        scope_id: key.0.clone(),
        slug,
        display_name: clean_title.to_string(),
        role_kind: "coordinator".to_string(),
        target_server_id: server_id.to_string(),
        target_project_id: key.0.clone(),
        target_session_id: key.1.clone(),
        target_global_ref: create_global_session_ref(server_id, &key.0, &key.1),
        previous_targets: Vec::new(),
        policy: RolePolicy {
            max_compactions: None,
            quiet_handoff: true,
        },
        version: 1,
        created_by: Some("auto-coordinator".to_string()),
        created_at: now.clone(),
        updated_at: now,
    };
    write_role_record(db, &record)?;
    Ok(Some(record))
}

/// Ensures the built-in `role:chief` address stays synchronized with `chief::read_record` during
/// owner-controlled Chief transitions (no-op if no Chief record exists yet).
pub fn sync_chief_role_address(
    db: &Connection,
    server_id: &str,
    new_key: &SessionKey,
    previous_key: Option<&SessionKey>,
    handoff_id: Option<&str>,
) -> Result<(), DomainStateError> {
    if let Some(old) = previous_key {
        carry_send_receipts(db, old, new_key)?;
    }
    let now = now_iso();
    let new_ref = create_global_session_ref(server_id, &new_key.0, &new_key.1);
    if let Some(mut existing) = read_role_by_scope_slug(db, "chief", "chief", "chief")? {
        if (
            existing.target_project_id.as_str(),
            existing.target_session_id.as_str(),
        ) != (new_key.0.as_str(), new_key.1.as_str())
        {
            let prev_target = PreviousRoleTarget {
                server_id: existing.target_server_id.clone(),
                project_id: existing.target_project_id.clone(),
                session_id: existing.target_session_id.clone(),
                global_ref: existing.target_global_ref.clone(),
                retired_at: now.clone(),
                handoff_id: handoff_id.map(str::to_string),
            };
            if !existing
                .previous_targets
                .iter()
                .any(|p| p.global_ref == prev_target.global_ref)
            {
                existing.previous_targets.push(prev_target);
            }
            existing.target_server_id = server_id.to_string();
            existing.target_project_id = new_key.0.clone();
            existing.target_session_id = new_key.1.clone();
            existing.target_global_ref = new_ref;
            existing.version += 1;
            existing.updated_at = now;
            write_role_record(db, &existing)?;
        }
        return Ok(());
    }
    let mut previous_targets = Vec::new();
    if let Some(prev) = previous_key {
        if prev != new_key {
            previous_targets.push(PreviousRoleTarget {
                server_id: server_id.to_string(),
                project_id: prev.0.clone(),
                session_id: prev.1.clone(),
                global_ref: create_global_session_ref(server_id, &prev.0, &prev.1),
                retired_at: now.clone(),
                handoff_id: handoff_id.map(str::to_string),
            });
        }
    }
    let record = RoleAddressRecord {
        role_id: "role_chief".to_string(),
        scope: "chief".to_string(),
        scope_id: "chief".to_string(),
        slug: "chief".to_string(),
        display_name: crate::chief::CHIEF_TITLE.to_string(),
        role_kind: "chief".to_string(),
        target_server_id: server_id.to_string(),
        target_project_id: new_key.0.clone(),
        target_session_id: new_key.1.clone(),
        target_global_ref: new_ref,
        previous_targets,
        policy: RolePolicy::default(),
        version: 1,
        created_by: Some("chief".to_string()),
        created_at: now.clone(),
        updated_at: now,
    };
    write_role_record(db, &record)
}

/// Retargets all `role_addresses` pointing at `old_key` onto `new_key` once `new_key` is verified
/// ready (used by committed handoffs and v1->v2 upgrades). Returns canonical addresses updated.
pub fn repoint_roles_for_handoff(
    db: &Connection,
    old_server_id: &str,
    old_key: &SessionKey,
    new_server_id: &str,
    new_key: &SessionKey,
    handoff_id: Option<&str>,
    explicit_role_id: Option<&str>,
) -> Result<Vec<String>, DomainStateError> {
    let now = now_iso();
    let new_ref = create_global_session_ref(new_server_id, &new_key.0, &new_key.1);
    let candidates = roles_pointing_at_target(db, old_key)?;
    if explicit_role_id.is_some_and(|rid| !candidates.iter().any(|r| r.role_id == rid))
        || candidates
            .iter()
            .any(|r| r.target_server_id != old_server_id)
    {
        return Err(forbidden(
            "The source no longer owns this role. Refresh before transferring.",
        ));
    }
    carry_send_receipts(db, old_key, new_key)?;
    let mut updated = Vec::new();
    for mut rec in candidates {
        if rec.target_server_id == new_server_id
            && rec.target_project_id == new_key.0
            && rec.target_session_id == new_key.1
        {
            updated.push(rec.canonical_address());
            continue;
        }
        let prev = PreviousRoleTarget {
            server_id: if rec.target_server_id.is_empty() {
                old_server_id.to_string()
            } else {
                rec.target_server_id.clone()
            },
            project_id: rec.target_project_id.clone(),
            session_id: rec.target_session_id.clone(),
            global_ref: rec.target_global_ref.clone(),
            retired_at: now.clone(),
            handoff_id: handoff_id.map(str::to_string),
        };
        if !rec
            .previous_targets
            .iter()
            .any(|p| p.global_ref == prev.global_ref)
        {
            rec.previous_targets.push(prev);
        }
        rec.target_server_id = new_server_id.to_string();
        rec.target_project_id = new_key.0.clone();
        rec.target_session_id = new_key.1.clone();
        rec.target_global_ref = new_ref.clone();
        rec.version += 1;
        rec.updated_at = now.clone();
        write_role_record(db, &rec)?;
        updated.push(rec.canonical_address());
    }
    Ok(updated)
}

/// Updates any role address pointing at a closed session when `/api/restorePreviousSession`
/// restores it into a new session ID.
pub fn carry_role_addresses_on_restore(
    db: &Connection,
    server_id: &str,
    old_key: &SessionKey,
    new_key: &SessionKey,
) {
    let Ok(roles) = roles_pointing_at_target(db, old_key) else {
        return;
    };
    let now = now_iso();
    let new_ref = create_global_session_ref(server_id, &new_key.0, &new_key.1);
    for mut rec in roles {
        rec.target_server_id = server_id.to_string();
        rec.target_project_id = new_key.0.clone();
        rec.target_session_id = new_key.1.clone();
        rec.target_global_ref = new_ref.clone();
        rec.version += 1;
        rec.updated_at = now.clone();
        let _ = write_role_record(db, &rec);
    }
}

/// True when `key` is a retired handoff source, silenced v1 backup, earlier Chief chat, or
/// retired role target, so late reports/messages must never wake it as an active owner.
pub fn is_session_retired_owner(db: &Connection, key: &SessionKey) -> bool {
    if is_v1_silenced(db, key) {
        return true;
    }
    if crate::chief::read_record(db).is_some_and(|chief| {
        chief
            .earlier
            .iter()
            .any(|e| e.project_id == key.0 && e.session_id == key.1)
    }) {
        return true;
    }
    let committed_source: bool = db
        .query_row(
            "SELECT 1 FROM role_handoffs \
             WHERE sourceProjectId = ?1 AND sourceSessionId = ?2 AND state = 'committed' LIMIT 1",
            params![key.0, key.1],
            |_| Ok(true),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or(false);
    if committed_source {
        return true;
    }
    if let Ok(all) = list_role_addresses(db, None, None, None) {
        for rec in all {
            if (
                rec.target_project_id.as_str(),
                rec.target_session_id.as_str(),
            ) == (key.0.as_str(), key.1.as_str())
            {
                return false;
            }
            if rec
                .previous_targets
                .iter()
                .any(|p| p.project_id == key.0 && p.session_id == key.1)
            {
                return true;
            }
        }
    }
    false
}

/// True if `candidate` is a verified successor (direct or chained) of `predecessor`.
pub fn is_verified_successor_of(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    predecessor: &SessionKey,
    candidate: &SessionKey,
) -> bool {
    if predecessor == candidate {
        return true;
    }
    let Some(succ) = resolve_verified_successor(db, repository, server_id, predecessor) else {
        return false;
    };
    succ.same_server && succ.project_id == candidate.0 && succ.session_id == candidate.1
}

/// Resolves the current verified open successor for a retired/handed-off/upgraded session.
/// Follows chains up to 8 hops with cycle protection. Returns `None` when `key` has not handed
/// off or when no verified open successor exists.
pub fn resolve_verified_successor(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    key: &SessionKey,
) -> Option<VerifiedSuccessor> {
    let mut visited: HashSet<(String, String, String)> = HashSet::new();
    visited.insert((server_id.to_string(), key.0.clone(), key.1.clone()));
    let mut current_server = server_id.to_string();
    let mut current_key = key.clone();
    let mut last_reason = String::new();
    let mut last_handoff_id: Option<String> = None;
    let mut last_role_addr: Option<String> = None;
    let mut moved = false;

    for _ in 0..8 {
        if current_server != server_id {
            break;
        }
        let next = next_hop_successor(db, server_id, &current_key);
        let Some((ns, np, nsid, reason, hid, raddr)) = next else {
            break;
        };
        if !visited.insert((ns.clone(), np.clone(), nsid.clone())) {
            return None;
        }
        current_server = ns;
        current_key = (np, nsid);
        last_reason = reason;
        if hid.is_some() {
            last_handoff_id = hid;
        }
        if raddr.is_some() {
            last_role_addr = raddr;
        }
        moved = true;
    }

    if !moved || (current_server == server_id && is_session_retired_owner(db, &current_key)) {
        return None;
    }

    let same_server = current_server == server_id;
    if same_server {
        let session = repository
            .get_session(&current_key.0, &current_key.1)
            .ok()
            .flatten()?;
        let lifecycle = effective_lifecycle_state(&session);
        if !matches!(lifecycle.as_str(), "running" | "sleeping") {
            return None;
        }
    }
    let global_ref = create_global_session_ref(&current_server, &current_key.0, &current_key.1);
    Some(VerifiedSuccessor {
        server_id: current_server,
        project_id: current_key.0,
        session_id: current_key.1,
        global_ref,
        same_server,
        reason: last_reason,
        handoff_id: last_handoff_id,
        role_address: last_role_addr,
    })
}

fn next_hop_successor(
    db: &Connection,
    server_id: &str,
    key: &SessionKey,
) -> Option<(
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
)> {
    // 1. Committed verified role handoff.
    if let Ok(Some((hid, role_id, ts, tp, tsid))) = db
        .query_row(
            "SELECT handoffId, roleId, targetServerId, targetProjectId, targetSessionId \
             FROM role_handoffs \
             WHERE sourceProjectId = ?1 AND sourceSessionId = ?2 AND state = 'committed' \
               AND targetProjectId IS NOT NULL AND targetSessionId IS NOT NULL \
             ORDER BY committedAt DESC, updatedAt DESC LIMIT 1",
            params![key.0, key.1],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .optional()
    {
        let role_addr = role_id
            .as_deref()
            .and_then(|rid| read_role_by_id(db, rid).ok().flatten())
            .map(|r| r.canonical_address());
        return Some((
            ts.unwrap_or_else(|| server_id.to_string()),
            tp,
            tsid,
            "committedHandoff".to_string(),
            Some(hid),
            role_addr,
        ));
    }

    // 2. v1 -> v2 coordinator upgrade mapping.
    let store = read_rollout_store(db);
    let map_key = format!("{}:{}", key.0, key.1);
    if let Some(target) = store.converted_to.get(&map_key) {
        let ts = parse_global_ref_triple(&target.global_ref)
            .map(|(sid, _, _)| sid)
            .unwrap_or_else(|| server_id.to_string());
        return Some((
            ts,
            target.project_id.clone(),
            target.session_id.clone(),
            "v1ToV2Upgrade".to_string(),
            None,
            None,
        ));
    }

    // 3. Retired Chief chat -> current pinned Chief.
    if let Some(chief) = crate::chief::read_record(db) {
        if chief
            .earlier
            .iter()
            .any(|e| e.project_id == key.0 && e.session_id == key.1)
            && (chief.project_id != key.0 || chief.session_id != key.1)
        {
            return Some((
                server_id.to_string(),
                chief.project_id,
                chief.session_id,
                "chiefReplaced".to_string(),
                None,
                Some("role:chief".to_string()),
            ));
        }
    }

    // 4. Role address whose previousTargets includes this session.
    if let Ok(all) = list_role_addresses(db, None, None, None) {
        for rec in all {
            if rec
                .previous_targets
                .iter()
                .any(|p| p.project_id == key.0 && p.session_id == key.1)
                && (rec.target_project_id != key.0 || rec.target_session_id != key.1)
            {
                return Some((
                    rec.target_server_id.clone(),
                    rec.target_project_id.clone(),
                    rec.target_session_id.clone(),
                    "roleAddressUpdated".to_string(),
                    None,
                    Some(rec.canonical_address()),
                ));
            }
        }
    }
    None
}

/// Resolves a `role:...` string (or `roleId`, or retired target lookup) to a verified target.
pub fn resolve_role_query(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    // Optional retired-target forwarding lookup (`targetProjectId` + `targetSessionId`).
    if let (Some(pid), Some(sid)) = (text("targetProjectId"), text("targetSessionId")) {
        let key = (pid.clone(), sid.clone());
        let retired = is_session_retired_owner(db, &key);
        let successor = resolve_verified_successor(db, repository, server_id, &key);
        let attached_roles: Vec<Value> = roles_pointing_at_target(db, &key)?
            .into_iter()
            .map(|r| r.to_json())
            .collect();
        return Ok(json!({
            "projectId": pid,
            "sessionId": sid,
            "retired": retired,
            "roles": attached_roles,
            "successor": successor.map(|s| json!({
                "serverId": s.server_id,
                "projectId": s.project_id,
                "sessionId": s.session_id,
                "globalRef": s.global_ref,
                "sameServer": s.same_server,
                "reason": s.reason,
                "handoffId": s.handoff_id,
                "roleAddress": s.role_address,
            })),
        }));
    }

    if let Some(role_id) = text("roleId") {
        let rec = read_role_by_id(db, &role_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!("No role address with id {role_id}."))
        })?;
        return Ok(decorate_resolved_role(db, repository, server_id, rec));
    }

    let address = text("address").ok_or_else(|| {
        DomainStateError::bad_request(
            "Pass `address` (such as `role:build-lead` or `role:chief`), `roleId`, or `targetProjectId` + `targetSessionId`.",
        )
    })?;
    let stripped = address
        .strip_prefix("role:")
        .or_else(|| address.strip_prefix("ROLE:"))
        .unwrap_or(&address)
        .trim();
    if stripped.is_empty() {
        return Err(DomainStateError::bad_request("Role address is empty."));
    }

    // Built-in `role:chief` fallback so Chief is always stably addressable even before manual setup.
    if stripped.eq_ignore_ascii_case("chief") {
        if let Some(rec) = read_role_by_scope_slug(db, "chief", "chief", "chief")? {
            return Ok(decorate_resolved_role(db, repository, server_id, rec));
        }
        let chief = crate::chief::read_record(db).ok_or_else(|| {
            DomainStateError::not_found("Ghostex AI has no active session on this computer.")
        })?;
        let global_ref = create_global_session_ref(server_id, &chief.project_id, &chief.session_id);
        let session = repository.get_session(&chief.project_id, &chief.session_id)?;
        let lifecycle = session
            .as_ref()
            .map(effective_lifecycle_state)
            .unwrap_or_else(|| "missing".to_string());
        return Ok(json!({
            "roleId": "role_chief",
            "address": "role:chief",
            "scope": "chief",
            "scopeId": "chief",
            "slug": "chief",
            "displayName": crate::chief::CHIEF_TITLE,
            "roleKind": "chief",
            "targetServerId": server_id,
            "targetProjectId": chief.project_id,
            "targetSessionId": chief.session_id,
            "targetGlobalRef": global_ref,
            "targetLifecycleState": lifecycle,
            "targetReady": matches!(lifecycle.as_str(), "running" | "sleeping"),
            "virtual": true,
        }));
    }

    let parts: Vec<&str> = stripped.split(':').collect();
    if parts.len() == 3 {
        let scope = parts[0].to_ascii_lowercase();
        let scope_id = parts[1];
        let slug = slugify_role(parts[2]);
        if let Some(rec) = read_role_by_scope_slug(db, &scope, scope_id, &slug)? {
            return Ok(decorate_resolved_role(db, repository, server_id, rec));
        }
        // Built-in GBot fallback `role:gbot:<bot-id-or-name>:<slug>`
        if scope == "gbot" {
            if let Some(resolved) = resolve_virtual_gbot_role(db, repository, server_id, scope_id)?
            {
                return Ok(resolved);
            }
        }
        return Err(DomainStateError::not_found(format!(
            "No role address registered for role:{scope}:{scope_id}:{slug}."
        )));
    }

    if parts.len() == 2 {
        let first = parts[0];
        let second = parts[1];
        if first.eq_ignore_ascii_case("gbot") {
            let slug = slugify_role(second);
            let all = list_role_addresses(db, Some("gbot"), None, None)?;
            let mut matches = all
                .into_iter()
                .filter(|r| r.scope_id.eq_ignore_ascii_case(second) || r.slug == slug);
            if let Some(rec) = matches.next() {
                if matches.next().is_some() {
                    return Err(DomainStateError::bad_request(
                        "Specify the full GBot role address.",
                    ));
                }
                return Ok(decorate_resolved_role(db, repository, server_id, rec));
            }
            if let Some(resolved) = resolve_virtual_gbot_role(db, repository, server_id, second)? {
                return Ok(resolved);
            }
            return Err(DomainStateError::not_found(format!(
                "No GBot or role address found for role:gbot:{second}."
            )));
        }
        if first.eq_ignore_ascii_case("team") {
            let slug = slugify_role(second);
            let all = list_role_addresses(db, Some("team"), None, None)?;
            let mut matches = all.into_iter().filter(|r| r.slug == slug);
            if let Some(rec) = matches.next() {
                if matches.next().is_some() {
                    return Err(DomainStateError::bad_request(
                        "Specify the full team role address.",
                    ));
                }
                return Ok(decorate_resolved_role(db, repository, server_id, rec));
            }
        }
        // `role:<projectId>:<slug>` shorthand
        let slug = slugify_role(second);
        if let Some(rec) = read_role_by_scope_slug(db, "project", first, &slug)? {
            return Ok(decorate_resolved_role(db, repository, server_id, rec));
        }
    }

    if parts.len() != 1 {
        return Err(DomainStateError::not_found(
            "No matching scoped role address.",
        ));
    }

    // Single slug lookup: prefer `projectId` context, then unique match across all scopes.
    let slug = slugify_role(stripped);
    if let Some(project_id) = text("projectId") {
        if let Some(rec) = read_role_by_scope_slug(db, "project", &project_id, &slug)? {
            return Ok(decorate_resolved_role(db, repository, server_id, rec));
        }
    }
    let matches: Vec<RoleAddressRecord> = list_role_addresses(db, None, None, None)?
        .into_iter()
        .filter(|r| r.slug == slug || r.display_name.eq_ignore_ascii_case(stripped))
        .collect();
    match matches.len() {
        1 => Ok(decorate_resolved_role(
            db,
            repository,
            server_id,
            matches.into_iter().next().expect("one match"),
        )),
        0 => Err(DomainStateError::not_found(format!(
            "No role address registered matching `role:{stripped}`."
        ))),
        _ => {
            let options: Vec<String> = matches.iter().map(|r| r.canonical_address()).collect();
            Err(DomainStateError::bad_request(format!(
                "Role address `role:{stripped}` is ambiguous. Specify one of: {}.",
                options.join(", ")
            )))
        }
    }
}

fn resolve_virtual_gbot_role(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    bot_ref: &str,
) -> Result<Option<Value>, DomainStateError> {
    let Some(bot) = crate::gbots::find_bot(db, bot_ref)? else {
        return Ok(None);
    };
    let sessions: Vec<_> = repository
        .list_sessions_excluding_stopped(Some(&bot.project_id))?
        .into_iter()
        .filter(|s| {
            crate::gbots::chat_of(s).is_some_and(|(id, _)| id == bot.bot_id)
                && matches!(
                    effective_lifecycle_state(s).as_str(),
                    "running" | "sleeping"
                )
        })
        .collect();
    // Prefer persistent `main` chat, then active standing chat, then newest open chat.
    let chosen = sessions
        .iter()
        .find(|s| {
            s.pointer("/runtimeSettings/gbot/main")
                .and_then(Value::as_bool)
                == Some(true)
        })
        .or_else(|| {
            sessions.iter().find(|s| {
                s.pointer("/runtimeSettings/gbot/standing")
                    .and_then(Value::as_bool)
                    == Some(true)
            })
        })
        .or_else(|| sessions.first());
    let Some(session) = chosen else {
        return Err(DomainStateError::not_found(format!(
            "GBot \"{}\" ({}) has no active chat yet.",
            bot.name, bot.bot_id
        )));
    };
    let sid = session
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let global_ref = create_global_session_ref(server_id, &bot.project_id, sid);
    let lifecycle = effective_lifecycle_state(session);
    Ok(Some(json!({
        "roleId": format!("role_gbot_{}", bot.bot_id),
        "address": format!("role:gbot:{}:main", bot.bot_id),
        "scope": "gbot",
        "scopeId": bot.bot_id,
        "slug": slugify_role(&bot.name),
        "displayName": bot.name,
        "roleKind": "gbot",
        "targetServerId": server_id,
        "targetProjectId": bot.project_id,
        "targetSessionId": sid,
        "targetGlobalRef": global_ref,
        "targetLifecycleState": lifecycle,
        "targetReady": matches!(lifecycle.as_str(), "running" | "sleeping"),
        "virtual": true,
    })))
}

fn decorate_resolved_role(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    rec: RoleAddressRecord,
) -> Value {
    let mut out = rec.to_json();
    let same_server = rec.target_server_id == server_id;
    let target_key = (rec.target_project_id.clone(), rec.target_session_id.clone());
    if same_server {
        let session = repository
            .get_session(&target_key.0, &target_key.1)
            .ok()
            .flatten();
        let lifecycle = session
            .as_ref()
            .map(effective_lifecycle_state)
            .unwrap_or_else(|| "missing".to_string());
        let ready = matches!(lifecycle.as_str(), "running" | "sleeping")
            && !is_session_retired_owner(db, &target_key);
        out["targetLifecycleState"] = json!(lifecycle);
        out["targetReady"] = json!(ready);
        out["sameServer"] = json!(true);
        if !ready {
            if let Some(succ) = resolve_verified_successor(db, repository, server_id, &target_key) {
                out["redirectedFrom"] = json!(rec.target_global_ref);
                out["targetServerId"] = json!(succ.server_id);
                out["targetProjectId"] = json!(succ.project_id);
                out["targetSessionId"] = json!(succ.session_id);
                out["targetGlobalRef"] = json!(succ.global_ref);
                out["targetReady"] = json!(true);
                out["redirectReason"] = json!(succ.reason);
            }
        }
    } else {
        out["sameServer"] = json!(false);
        out["targetReady"] = json!(false);
    }
    out
}

#[path = "role_addresses/operation.rs"]
mod operation;
pub(crate) use operation::handle_role_addresses_http;

fn parse_global_ref_triple(raw: &str) -> Option<(String, String, String)> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    if parts.len() == 3 && !parts[0].is_empty() && !parts[1].is_empty() && !parts[2].is_empty() {
        Some((
            parts[0].to_string(),
            parts[1].to_string(),
            parts[2].to_string(),
        ))
    } else {
        None
    }
}

fn resolve_target_triple(
    default_server_id: &str,
    params: &Map<String, Value>,
) -> Result<(String, String, String), DomainStateError> {
    if let Some(global_ref) = params
        .get("targetGlobalRef")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return parse_global_ref_triple(global_ref).ok_or_else(|| {
            DomainStateError::bad_request(format!(
                "Invalid targetGlobalRef `{global_ref}`. Expected S...:P...:G...."
            ))
        });
    }
    let pid = params
        .get("targetProjectId")
        .or_else(|| params.get("projectId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let sid = params
        .get("targetSessionId")
        .or_else(|| params.get("sessionId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let (Some(project_id), Some(session_id)) = (pid, sid) else {
        return Err(DomainStateError::bad_request(
            "Pass targetGlobalRef or targetProjectId + targetSessionId.",
        ));
    };
    let server_id = params
        .get("targetServerId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_server_id)
        .to_string();
    Ok((server_id, project_id, session_id))
}

pub(super) fn verify_local_target_ready(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    role_kind: &str,
) -> Result<(), DomainStateError> {
    let session = repository.get_session(&key.0, &key.1)?.ok_or_else(|| {
        DomainStateError::not_found("Target session does not exist on this computer.")
    })?;
    let lifecycle = effective_lifecycle_state(&session);
    if !matches!(lifecycle.as_str(), "running" | "sleeping") {
        return Err(DomainStateError::bad_request(format!(
            "Target session is {lifecycle} and not ready to own a role address."
        )));
    }
    if is_session_retired_owner(db, key) {
        return Err(DomainStateError::bad_request(
            "Target session is a retired backup and cannot own an active role address.",
        ));
    }
    match role_kind {
        "coordinator" => {
            if crate::chief::read_record(db).is_some_and(|r| r.key() == *key)
                || crate::gbots::chat_of(&session).is_some()
            {
                return Err(forbidden(
                    "Use the separate Ghostex AI (chief) or GBot role.",
                ));
            }
            if read_coordinator(db, &key.0, &key.1)?.is_none() {
                return Err(DomainStateError::bad_request(
                    "Target session is not registered as a coordinator yet.",
                ));
            }
        }
        "chief" => {
            let is_chief = crate::chief::read_record(db).is_some_and(|c| c.key() == *key);
            if !is_chief {
                return Err(DomainStateError::bad_request(
                    "Target session is not the pinned Ghostex AI session.",
                ));
            }
        }
        "gbot" => {
            if crate::gbots::chat_of(&session).is_none() {
                return Err(DomainStateError::bad_request(
                    "Target session is not a GBot chat.",
                ));
            }
        }
        _ => {}
    }
    Ok(())
}
