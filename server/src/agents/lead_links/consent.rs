//! Per-session Lead consent gate and compaction-safe standing lead role.
//!
//! CDXC:LeadLinks 2026-12-16 DECISION (Lead Boost page 2a139440c31fb3e2b1fd7ce2a314cabd):
//! User picked `boost-gated-cli` + `standing-lead-role`:
//! - Keep leads hidden from normal UI and locked on ordinary chats until the user explicitly
//!   invokes the `*Lead` Boost or asks for `ghostex lead` (or `use ghostex leads command`).
//! - When `*Lead` activates on a chat without a custom standing role, attach a concise hands-on
//!   Lead role note so lead discipline and worker tracking survive `/compact`.
//!
//! CDXC:LeadLinks 2026-12-29 DECISION in project_switch.rs: the one exception is a project the user
//! enabled leads for in its settings; its chats need no word of their own.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use super::records::{read_json_metadata, write_json_metadata};
use crate::agents::standing_role;
use crate::coordinators::{in_write_transaction, now_iso, SessionKey};
use crate::domain::DomainStateError;

const LEAD_ENABLED_METADATA_KEY: &str = "leadEnabledSessions.v1";

pub const DEFAULT_LEAD_STANDING_ROLE: &str = "Hands-on Lead: keep discussing, designing, and editing directly with the user here, and delegate parallel or cross-harness subtasks via `ghostex lead start|link|status|unlink|stop` (`ghostex lead guide`). Stay a regular chat (never promote to Coordinator). Run `ghostex lead status` after compaction to recall open workers.";

pub const LEAD_CONSENT_REFUSAL: &str = "Lead mode is locked on this chat until the user uses the Lead Boost (*Lead) or explicitly asks for 'ghostex lead' (or 'use ghostex leads command'), or enables leads for this project in its settings. Do not link sessions unasked.";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LeadEnabledStore {
    #[serde(default)]
    sessions: BTreeMap<String, LeadEnabledEntry>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LeadEnabledEntry {
    enabled_at: String,
    #[serde(default)]
    auto_standing_role: bool,
}

fn map_key(key: &SessionKey) -> String {
    format!("{}:{}", key.0, key.1)
}

fn read_store(db: &Connection) -> LeadEnabledStore {
    read_json_metadata(db, LEAD_ENABLED_METADATA_KEY)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn write_store(db: &Connection, store: &LeadEnabledStore) -> Result<(), DomainStateError> {
    let value = serde_json::to_value(store).unwrap_or_else(|_| serde_json::json!({}));
    write_json_metadata(db, LEAD_ENABLED_METADATA_KEY, &value)
}

/// Whether a user-authored message invokes the `*Lead` Boost pill.
pub fn user_message_uses_lead_boost(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.starts_with('/') || trimmed.starts_with('!') {
        return false;
    }
    crate::boosts::used_in(text).0.contains(&"lead")
}

/// Whether a user-authored message grants Lead consent (`*Lead` Boost or explicit `ghostex lead` /
/// `use ghostex leads command` wording).
pub fn user_message_grants_lead(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.starts_with('/') || trimmed.starts_with('!') {
        return false;
    }
    if user_message_uses_lead_boost(text) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("ghostex lead") || lower.contains("use ghostex leads command")
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LeadConsentGrant {
    pub newly_enabled: bool,
    pub attached_auto_role: bool,
}

/// Unlocks Lead commands for `key` after explicit user consent. When `attach_auto_role` is true
/// and the session has no standing role yet, attaches [`DEFAULT_LEAD_STANDING_ROLE`] so lead
/// discipline survives compaction.
pub fn grant_lead_consent(
    db: &Connection,
    key: &SessionKey,
    attach_auto_role: bool,
    session: Option<&Value>,
) -> Result<LeadConsentGrant, DomainStateError> {
    let mut grant = LeadConsentGrant::default();
    let k = map_key(key);
    let mut should_write_role = false;
    in_write_transaction(db, |db| {
        let mut store = read_store(db);
        let existed = store.sessions.contains_key(&k);
        if !existed {
            grant.newly_enabled = true;
            store.sessions.insert(
                k.clone(),
                LeadEnabledEntry {
                    enabled_at: now_iso(),
                    auto_standing_role: false,
                },
            );
        }
        if attach_auto_role && standing_role::read_standing_role(db, &key.0, &key.1).is_none() {
            should_write_role = true;
            if let Some(entry) = store.sessions.get_mut(&k) {
                entry.auto_standing_role = true;
            }
        }
        if grant.newly_enabled || should_write_role {
            write_store(db, &store)?;
        }
        Ok(())
    })?;
    if should_write_role {
        if standing_role::write_standing_role(db, key, DEFAULT_LEAD_STANDING_ROLE, session).is_ok()
        {
            grant.attached_auto_role = true;
        }
    }
    Ok(grant)
}

/// Rolls back a just-recorded consent grant when the user send itself failed.
pub fn rollback_lead_consent(db: &Connection, key: &SessionKey, grant: LeadConsentGrant) {
    if grant.attached_auto_role {
        if standing_role::read_standing_role(db, &key.0, &key.1)
            .is_some_and(|record| record.role == DEFAULT_LEAD_STANDING_ROLE)
        {
            let _ = standing_role::clear_standing_role(db, &key.0, &key.1);
        }
    }
    if grant.newly_enabled {
        let k = map_key(key);
        let _ = in_write_transaction(db, |db| {
            let mut store = read_store(db);
            if store.sessions.remove(&k).is_some() {
                write_store(db, &store)?;
            }
            Ok(())
        });
    }
}

pub fn is_lead_enabled(db: &Connection, key: &SessionKey) -> bool {
    read_store(db).sessions.contains_key(&map_key(key))
}

/// Clears the auto-attached standing lead role (leaving any custom user role untouched) when
/// stopping lead mode via `stopLeading` / `ghostex lead stop`.
pub fn clear_auto_lead_standing_role(db: &Connection, key: &SessionKey) {
    let k = map_key(key);
    let was_auto = read_store(db)
        .sessions
        .get(&k)
        .is_some_and(|entry| entry.auto_standing_role);
    if !was_auto {
        return;
    }
    if standing_role::read_standing_role(db, &key.0, &key.1)
        .is_some_and(|record| record.role == DEFAULT_LEAD_STANDING_ROLE)
    {
        let _ = standing_role::clear_standing_role(db, &key.0, &key.1);
    }
    let _ = in_write_transaction(db, |db| {
        let mut store = read_store(db);
        if let Some(entry) = store.sessions.get_mut(&k) {
            entry.auto_standing_role = false;
            write_store(db, &store)?;
        }
        Ok(())
    });
}

/// Checks whether an agent session (`lead`) is allowed to create/attach lead links.
/// Permitted when:
/// - the user granted Lead consent on `lead` (`*Lead` Boost or `"ghostex lead"` / `"use ghostex leads command"`),
/// - the user enabled leads for its project in Settings (project_switch.rs),
/// - `lead` already leads at least one local or remote session, or
/// - `lead` is itself a linked worker (preserving 2-level sub-leads).
pub fn lead_consent_refusal(
    db: &Connection,
    lead: &SessionKey,
) -> Result<Option<&'static str>, DomainStateError> {
    if is_lead_enabled(db, lead)
        || super::project_allows_leads(db, &lead.0)?
        || super::has_links_of_lead(db, &lead.0, &lead.1)?
        || super::has_remote_links_of_lead(db, &lead.0, &lead.1)
        || super::read_lead_link(db, &lead.0, &lead.1)?.is_some()
    {
        return Ok(None);
    }
    Ok(Some(LEAD_CONSENT_REFUSAL))
}
