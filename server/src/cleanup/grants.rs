//! Owner-granted scoped archive grants (`cleanup_scope_grants`) and cleanup retention/opt-in
//! policy (`metadata.cleanupPolicy`).
//!
//! CDXC:Security 2026-12-13 WHY:
//! GitHub #1604 needs Chiefs to archive finished team chats, retired handoff backups, and old
//! GBot routine chats (whose `openedBy` is `routine:<id>`) without weakening owner approvals.
//! Only the owner at their own device (`Principal::is_users_own_caller`) may grant, revoke, or
//! change cleanup policies. Grants are strictly scoped by role, category, target, and expiry, and
//! only ever authorize reversible `archive`, never permanent deletion or remote branch deletion.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::coordinators::now_iso;
use crate::domain::DomainStateError;
use crate::security::Principal;

const POLICY_METADATA_KEY: &str = "cleanupPolicy";

pub const ALLOWED_SCOPE_KINDS: &[&str] = &[
    "gbot_routine_chats",
    "retired_backups",
    "finished_team_chats",
];

pub const ALLOWED_AUTO_CLEANUP_CATEGORIES: &[&str] = &[
    "rebuildable_cache",
    "retired_backup_chat",
    "expired_scratch",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeGrantRecord {
    pub grant_id: String,
    pub grantee_role: String,
    pub scope_kind: String,
    pub scope_target: String,
    pub actions: Vec<String>,
    pub granted_by: String,
    pub reason: String,
    pub expires_at: Option<String>,
    pub revoked_at: Option<String>,
    pub created_at: String,
}

impl ScopeGrantRecord {
    pub fn is_active_at(&self, now_iso_str: &str) -> bool {
        if self.revoked_at.is_some() {
            return false;
        }
        if let Some(exp) = self.expires_at.as_deref() {
            if !matches!((chrono::DateTime::parse_from_rfc3339(exp),chrono::DateTime::parse_from_rfc3339(now_iso_str)),(Ok(end),Ok(now)) if end>now)
            {
                return false;
            }
        }
        self.actions.iter().any(|a| a == "archive")
    }

    pub fn to_json(&self) -> Value {
        let now = now_iso();
        json!({
            "grantId": self.grant_id,
            "granteeRole": self.grantee_role,
            "scopeKind": self.scope_kind,
            "scopeTarget": self.scope_target,
            "actions": self.actions,
            "grantedBy": self.granted_by,
            "reason": self.reason,
            "expiresAt": self.expires_at,
            "revokedAt": self.revoked_at,
            "active": self.is_active_at(&now),
            "createdAt": self.created_at,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPolicy {
    pub archived_chat_retention_days: u32,
    pub backup_retention_days: u32,
    pub scratch_retention_days: u32,
    pub cache_retention_days: u32,
    pub auto_cleanup_categories: Vec<String>,
}

impl Default for CleanupPolicy {
    fn default() -> Self {
        Self {
            archived_chat_retention_days: 90,
            backup_retention_days: 30,
            scratch_retention_days: 14,
            cache_retention_days: 7,
            auto_cleanup_categories: Vec::new(),
        }
    }
}

fn sql_error(err: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite cleanup grants error: {err}"),
    }
}

fn forbidden(msg: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: msg.into(),
    }
}

fn require_real_owner(caller: &Principal, action: &str) -> Result<String, DomainStateError> {
    if !caller.is_users_own_caller() {
        return Err(forbidden(format!(
            "Only you at your own device can {action}. Agents and Ghostex AI cannot grant or widen cleanup scope."
        )));
    }
    Ok(match caller {
        Principal::Owner { device_id } => format!("owner:{device_id}"),
        Principal::Device { device_id } => format!("device:{device_id}"),
        Principal::LocalAgent => "owner:terminal".to_string(),
        _ => "owner".to_string(),
    })
}

fn row_to_grant(row: &rusqlite::Row<'_>) -> rusqlite::Result<ScopeGrantRecord> {
    let actions_str: String = row.get(4)?;
    Ok(ScopeGrantRecord {
        grant_id: row.get(0)?,
        grantee_role: row.get(1)?,
        scope_kind: row.get(2)?,
        scope_target: row.get(3)?,
        actions: serde_json::from_str(&actions_str).unwrap_or_default(),
        granted_by: row.get(5)?,
        reason: row.get(6)?,
        expires_at: row.get(7)?,
        revoked_at: row.get(8)?,
        created_at: row.get(9)?,
    })
}

pub fn create_grant(
    db: &Connection,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<ScopeGrantRecord, DomainStateError> {
    let granted_by = require_real_owner(caller, "grant a cleanup archive scope")?;
    let text = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let grantee_role = text("granteeRole")
        .unwrap_or_else(|| "chief".to_string())
        .to_ascii_lowercase();
    if grantee_role != "chief" {
        return Err(DomainStateError::bad_request(
            "granteeRole must be `chief`.",
        ));
    }
    let scope_kind = text("scopeKind")
        .ok_or_else(|| {
            DomainStateError::bad_request(format!(
                "Pass scopeKind: one of {}.",
                ALLOWED_SCOPE_KINDS.join(", ")
            ))
        })?
        .to_ascii_lowercase();
    if !ALLOWED_SCOPE_KINDS.contains(&scope_kind.as_str()) {
        return Err(DomainStateError::bad_request(format!(
            "Unsupported scopeKind `{scope_kind}`. Use one of: {}.",
            ALLOWED_SCOPE_KINDS.join(", ")
        )));
    }
    if params.contains_key("scopeTarget") && text("scopeTarget").is_none() {
        return Err(DomainStateError::bad_request(
            "A blank grant target cannot grant access to all chats.",
        ));
    }
    let scope_target = text("scopeTarget").unwrap_or_else(|| "*".to_string());
    if scope_target != "*"
        && !scope_target.starts_with("bot:")
        && !scope_target.starts_with("project:")
    {
        return Err(DomainStateError::bad_request(
            "scopeTarget must be `*`, `bot:<botId>`, or `project:<projectId>`.",
        ));
    }
    // Grants are strictly limited to reversible `archive`; never allow permanent deletion.
    if let Some(actions) = params.get("actions") {
        let req_actions = actions
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| DomainStateError::bad_request("Specify the archive action."))?;
        for action in req_actions {
            if action.as_str() != Some("archive") {
                return Err(forbidden(
                    "Scoped cleanup grants only authorize reversible `archive`, never irreversible deletion or remote branch deletion.",
                ));
            }
        }
    }
    let now = now_iso();
    if params.contains_key("expiresAt")
        && (text("expiresAt").is_none() || params.contains_key("expiresHours"))
        || params
            .get("expiresHours")
            .is_some_and(|v| v.as_u64().is_none_or(|n| !(1..=8760).contains(&n)))
    {
        return Err(DomainStateError::bad_request("Pass one valid expiration."));
    }
    let expires_at = if let Some(exp) = text("expiresAt") {
        let expiry = chrono::DateTime::parse_from_rfc3339(&exp).map_err(|_| {
            DomainStateError::bad_request("Use an expiration date with a time zone.")
        })?;
        if expiry <= chrono::Utc::now() {
            return Err(DomainStateError::bad_request(
                "The expiration must be in the future.",
            ));
        }
        Some(expiry.with_timezone(&chrono::Utc).to_rfc3339())
    } else if let Some(hours) = params.get("expiresHours").and_then(Value::as_u64) {
        let clamped = hours.clamp(1, 24 * 365);
        Some(
            (chrono::Utc::now() + chrono::Duration::hours(clamped as i64))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        )
    } else {
        None
    };
    let grant = ScopeGrantRecord {
        grant_id: format!("cgrant_{}", &Uuid::new_v4().simple().to_string()[..12]),
        grantee_role,
        scope_kind,
        scope_target,
        actions: vec!["archive".to_string()],
        granted_by,
        reason: text("reason").unwrap_or_default(),
        expires_at,
        revoked_at: None,
        created_at: now,
    };
    db.execute(
        "INSERT INTO cleanup_scope_grants ( \
            grantId, granteeRole, scopeKind, scopeTarget, actionsJson, grantedBy, reason, expiresAt, revokedAt, createdAt \
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9)",
        params![
            grant.grant_id,
            grant.grantee_role,
            grant.scope_kind,
            grant.scope_target,
            serde_json::to_string(&grant.actions).unwrap_or_else(|_| "[\"archive\"]".into()),
            grant.granted_by,
            grant.reason,
            grant.expires_at,
            grant.created_at,
        ],
    )
    .map_err(sql_error)?;
    Ok(grant)
}

pub fn revoke_grant(
    db: &Connection,
    caller: &Principal,
    grant_id: &str,
) -> Result<bool, DomainStateError> {
    let _ = require_real_owner(caller, "revoke a cleanup archive scope grant")?;
    let changed = db
        .execute(
            "UPDATE cleanup_scope_grants SET revokedAt = ?2 WHERE grantId = ?1 AND revokedAt IS NULL",
            params![grant_id, now_iso()],
        )
        .map_err(sql_error)?;
    Ok(changed > 0)
}

pub fn list_grants(
    db: &Connection,
    active_only: bool,
) -> Result<Vec<ScopeGrantRecord>, DomainStateError> {
    let mut stmt = db
        .prepare(
            "SELECT grantId, granteeRole, scopeKind, scopeTarget, actionsJson, grantedBy, reason, expiresAt, revokedAt, createdAt \
             FROM cleanup_scope_grants ORDER BY createdAt DESC",
        )
        .map_err(sql_error)?;
    let now = now_iso();
    let mut out = Vec::new();
    let rows = stmt.query_map([], row_to_grant).map_err(sql_error)?;
    for row in rows {
        let rec = row.map_err(sql_error)?;
        if active_only && !rec.is_active_at(&now) {
            continue;
        }
        out.push(rec);
    }
    Ok(out)
}

/// Finds an active owner-granted archive scope matching `(grantee_role, scope_kind)` and any of
/// `target_candidates` (e.g. `["bot:b_abc", "project:P1", "*"]`).
pub fn find_matching_archive_grant(
    db: &Connection,
    grantee_role: &str,
    scope_kind: &str,
    target_candidates: &[String],
) -> Option<ScopeGrantRecord> {
    let grants = list_grants(db, true).ok()?;
    grants.into_iter().find(|g| {
        g.grantee_role == grantee_role
            && g.scope_kind == scope_kind
            && (g.scope_target == "*"
                || target_candidates.iter().any(|cand| cand == &g.scope_target))
    })
}

pub fn read_policy(db: &Connection) -> CleanupPolicy {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        params![POLICY_METADATA_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|s| serde_json::from_str::<CleanupPolicy>(&s).ok())
    .unwrap_or_default()
}

pub fn write_policy(
    db: &Connection,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<CleanupPolicy, DomainStateError> {
    let _ = require_real_owner(caller, "update cleanup retention or auto-cleanup policy")?;
    let mut policy = read_policy(db);
    if let Some(d) = params
        .get("archivedChatRetentionDays")
        .and_then(Value::as_u64)
    {
        policy.archived_chat_retention_days = d.clamp(1, 3650) as u32;
    }
    if let Some(d) = params.get("backupRetentionDays").and_then(Value::as_u64) {
        policy.backup_retention_days = d.clamp(1, 3650) as u32;
    }
    if let Some(d) = params.get("scratchRetentionDays").and_then(Value::as_u64) {
        policy.scratch_retention_days = d.clamp(1, 3650) as u32;
    }
    if let Some(d) = params.get("cacheRetentionDays").and_then(Value::as_u64) {
        policy.cache_retention_days = d.clamp(1, 3650) as u32;
    }
    if let Some(cats) = params
        .get("autoCleanupCategories")
        .and_then(Value::as_array)
    {
        let mut next = Vec::new();
        for c in cats {
            let Some(name) = c.as_str().map(str::trim) else {
                continue;
            };
            if !ALLOWED_AUTO_CLEANUP_CATEGORIES.contains(&name) {
                return Err(forbidden(format!(
                    "Category `{name}` cannot be opted into automatic cleanup (allowed: {}). Irreversible deletions and remote branches always require explicit approval.",
                    ALLOWED_AUTO_CLEANUP_CATEGORIES.join(", ")
                )));
            }
            if !next.iter().any(|existing| existing == name) {
                next.push(name.to_string());
            }
        }
        policy.auto_cleanup_categories = next;
    }
    let json_text = serde_json::to_string(&policy).unwrap_or_else(|_| "{}".into());
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![POLICY_METADATA_KEY, json_text, now_iso()],
    )
    .map_err(sql_error)?;
    Ok(policy)
}
