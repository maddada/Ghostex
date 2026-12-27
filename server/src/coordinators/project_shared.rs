//! Project-level Shared Memory (`PM1`, `PM2`, ...) and Project-level Shared Standing Rules
//! (`PSR1`, `PSR2`, ...) inherited automatically by every coordinator in the same project
//! (CDXC:Coordinators 2026-12-27 MEM-1).
//!
//! Zero SQLite migrations & go-back safety:
//! - Shared memory lives in additive `metadata` key `coordinatorProjectMemory/v1/<projectId>`.
//! - Shared standing rules live in additive `metadata` key
//!   `coordinatorProjectStandingRules/v1/<projectId>`.
//! - Every security guarantee from W218 (B1 owner-only confirmation, B2 unchanged pending rules
//!   stay pending on Control panel saves and proposal applies, L2 owner-only removal of active
//!   rules, L3 Inbox Undo restores rejected rules) applies identically to shared standing rules.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::playbook::{read_metadata, write_metadata};
use super::records::{
    memory_bloat_warning, memory_release_hint, memory_standing_rule_hint, now_iso,
    resolve_memory_selector, CoordinatorMemoryNote, COORDINATOR_MEMORY_NOTE_MAX_CHARS,
};
use super::standing_rules::{
    rule_needs_confirmation, RuleTrigger, StandingRule, MAX_STANDING_RULES, MAX_STANDING_RULE_CHARS,
};
use crate::domain::DomainStateError as Error;

const SHARED_MEMORY_KEY_PREFIX: &str = "coordinatorProjectMemory/v1";
const SHARED_RULES_KEY_PREFIX: &str = "coordinatorProjectStandingRules/v1";
pub const PROJECT_SHARED_MEMORY_MAX_NOTES: usize = 40;
pub const SHARED_RULE_SCOPE_LINE: &str = "Scope: Shared across this project";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StoredSharedNote {
    id: String,
    text: String,
    created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    for_release: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SharedMemoryStore {
    next_id: u64,
    notes: Vec<StoredSharedNote>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SharedRulesStore {
    next_id: u64,
    rules: Vec<StandingRule>,
}

fn bad(message: impl Into<String>) -> Error {
    Error::bad_request(message.into())
}

fn memory_storage_key(project_id: &str) -> String {
    format!("{SHARED_MEMORY_KEY_PREFIX}/{project_id}")
}

fn rules_storage_key(project_id: &str) -> String {
    format!("{SHARED_RULES_KEY_PREFIX}/{project_id}")
}

fn read_memory_store(db: &Connection, project_id: &str) -> SharedMemoryStore {
    if project_id.trim().is_empty() {
        return SharedMemoryStore::default();
    }
    let Ok(val) = read_metadata(db, &memory_storage_key(project_id)) else {
        return SharedMemoryStore::default();
    };
    let mut store = serde_json::from_value::<SharedMemoryStore>(val).unwrap_or_default();
    let now = now_iso();
    let current_version = crate::constants::GXSERVER_VERSION;
    let mut max_num = store.next_id;
    let mut active = Vec::with_capacity(store.notes.len());
    for mut row in store.notes {
        let trimmed = row.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        row.text = trimmed.to_string();
        if let Some(num) = row
            .id
            .trim()
            .to_ascii_uppercase()
            .strip_prefix("PM")
            .and_then(|n| n.parse::<u64>().ok())
        {
            max_num = max_num.max(num);
        }
        if row.id.trim().is_empty() {
            max_num = max_num.saturating_add(1).max(1);
            row.id = format!("PM{max_num}");
        }
        let probe = CoordinatorMemoryNote {
            id: row.id.clone(),
            text: row.text.clone(),
            created_at: row.created_at.clone(),
            until: row.until.clone(),
            for_release: row.for_release.clone(),
        };
        if !probe.is_expired(&now, current_version) {
            active.push(row);
        }
    }
    store.next_id = max_num;
    store.notes = active;
    store
}

fn write_memory_store(
    db: &Connection,
    project_id: &str,
    store: &SharedMemoryStore,
) -> Result<(), Error> {
    write_metadata(db, &memory_storage_key(project_id), &json!(store))
}

fn read_rules_store(db: &Connection, project_id: &str) -> SharedRulesStore {
    if project_id.trim().is_empty() {
        return SharedRulesStore::default();
    }
    let Ok(val) = read_metadata(db, &rules_storage_key(project_id)) else {
        return SharedRulesStore::default();
    };
    serde_json::from_value::<SharedRulesStore>(val).unwrap_or_default()
}

fn write_rules_store(
    db: &Connection,
    project_id: &str,
    store: &SharedRulesStore,
) -> Result<(), Error> {
    write_metadata(db, &rules_storage_key(project_id), &json!(store))
}

/// Reads active (non-expired) shared memory notes for `project_id`.
pub fn read_shared_memory(db: &Connection, project_id: &str) -> Vec<CoordinatorMemoryNote> {
    read_memory_store(db, project_id)
        .notes
        .into_iter()
        .map(|row| CoordinatorMemoryNote {
            id: row.id,
            text: row.text,
            created_at: row.created_at,
            until: row.until,
            for_release: row.for_release,
        })
        .collect()
}

/// Serializes shared memory notes in the same JSON shape as `CoordinatorRecord::memory_value`.
pub fn shared_memory_value(notes: &[CoordinatorMemoryNote]) -> Value {
    Value::Array(
        notes
            .iter()
            .map(|note| {
                let mut obj = serde_json::Map::new();
                if !note.id.is_empty() {
                    obj.insert("id".to_string(), json!(note.id));
                }
                obj.insert("text".to_string(), json!(note.text));
                obj.insert("createdAt".to_string(), json!(note.created_at));
                if let Some(until) = note.until.as_deref().filter(|s| !s.is_empty()) {
                    obj.insert("until".to_string(), json!(until));
                }
                if let Some(for_release) = note.for_release.as_deref().filter(|s| !s.is_empty()) {
                    obj.insert("forRelease".to_string(), json!(for_release));
                }
                Value::Object(obj)
            })
            .collect(),
    )
}

/// Persists an owner-submitted shared memory list (from Control panel or mobile Memory sheet),
/// keeping existing IDs, creation timestamps, and expiry metadata on retained notes.
pub fn save_owner_shared_memory(
    db: &Connection,
    project_id: &str,
    incoming: &[String],
) -> Result<Vec<CoordinatorMemoryNote>, Error> {
    if project_id.trim().is_empty() {
        return Err(bad("Project ID is required to save shared memory."));
    }
    let mut store = read_memory_store(db, project_id);
    let old_notes = store.notes.clone();
    let now = now_iso();
    let mut next_notes: Vec<StoredSharedNote> = Vec::new();
    for raw in incoming {
        let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty()
            || next_notes
                .iter()
                .any(|kept| kept.text.eq_ignore_ascii_case(&text))
        {
            continue;
        }
        if text.chars().count() > COORDINATOR_MEMORY_NOTE_MAX_CHARS {
            return Err(bad(format!(
                "Keep a shared note to one line under {COORDINATOR_MEMORY_NOTE_MAX_CHARS} characters."
            )));
        }
        if let Some(prev) = old_notes
            .iter()
            .find(|existing| existing.text.eq_ignore_ascii_case(&text))
        {
            next_notes.push(StoredSharedNote {
                id: prev.id.clone(),
                text,
                created_at: prev.created_at.clone(),
                until: prev.until.clone(),
                for_release: prev.for_release.clone(),
            });
        } else {
            store.next_id = store.next_id.saturating_add(1).max(1);
            next_notes.push(StoredSharedNote {
                id: format!("PM{}", store.next_id),
                text,
                created_at: now.clone(),
                until: None,
                for_release: None,
            });
        }
    }
    if next_notes.len() > PROJECT_SHARED_MEMORY_MAX_NOTES {
        return Err(bad(format!(
            "Shared project memory holds at most {PROJECT_SHARED_MEMORY_MAX_NOTES} notes. Forget or merge old ones first."
        )));
    }
    store.notes = next_notes;
    write_memory_store(db, project_id, &store)?;
    Ok(read_shared_memory(db, project_id))
}

/// Outcome metadata from updating shared project memory via `/api/updateCoordinator` (`shared: true`).
#[derive(Default)]
pub struct SharedMemoryUpdateInfo {
    pub saved_id: Option<String>,
    pub saved_number: Option<usize>,
    pub replaced_notes: Vec<Value>,
    pub overlapping_notes: Vec<Value>,
    pub bloat_warning: Option<String>,
    pub release_hint: Option<String>,
    pub standing_rule_hint: Option<String>,
}

/// Applies `remember`, `forget`, `replaces`, `until`, `forRelease`, or `memory` onto the project's
/// shared memory store.
pub fn apply_shared_memory_update(
    db: &Connection,
    project_id: &str,
    params: &Map<String, Value>,
) -> Result<(Vec<CoordinatorMemoryNote>, SharedMemoryUpdateInfo), Error> {
    if project_id.trim().is_empty() {
        return Err(bad("Project ID is required for shared project memory."));
    }
    let mut store = read_memory_store(db, project_id);
    let mut info = SharedMemoryUpdateInfo::default();

    if let Some(notes) = params.get("memory").and_then(Value::as_array) {
        let strings: Vec<String> = notes
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let saved = save_owner_shared_memory(db, project_id, &strings)?;
        return Ok((saved, info));
    }

    if let Some(raw_note) = params.get("remember").and_then(Value::as_str) {
        let note = raw_note.split_whitespace().collect::<Vec<_>>().join(" ");
        if note.is_empty() {
            return Err(bad("The shared note is empty."));
        }
        if note.chars().count() > COORDINATOR_MEMORY_NOTE_MAX_CHARS {
            return Err(bad(format!(
                "Keep a shared note to one line under {COORDINATOR_MEMORY_NOTE_MAX_CHARS} characters."
            )));
        }
        let now = now_iso();
        let current_version = crate::constants::GXSERVER_VERSION;
        let until = match params
            .get("until")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let valid = chrono::DateTime::parse_from_rfc3339(raw).is_ok()
                    || chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok();
                if !valid {
                    return Err(bad(
                        "Invalid --until value. Use YYYY-MM-DD (for example 2026-12-31) or an RFC3339 timestamp.",
                    ));
                }
                let probe = CoordinatorMemoryNote {
                    id: String::new(),
                    text: String::new(),
                    created_at: now.clone(),
                    until: Some(raw.to_string()),
                    for_release: None,
                };
                if probe.is_expired(&now, current_version) {
                    return Err(bad(format!(
                        "--until {raw} is already in the past; pick today or a future date."
                    )));
                }
                Some(raw.to_string())
            }
            None => None,
        };
        let for_release = match params
            .get("forRelease")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let Some(parsed_rel) = super::later_hygiene::parse_semver_token(raw) else {
                    return Err(bad(
                        "Invalid --for-release value. Use a version like 14.4.0.",
                    ));
                };
                let normalized = format!(
                    "{}.{}.{}",
                    parsed_rel.major, parsed_rel.minor, parsed_rel.patch
                );
                let probe = CoordinatorMemoryNote {
                    id: String::new(),
                    text: String::new(),
                    created_at: now.clone(),
                    until: None,
                    for_release: Some(normalized.clone()),
                };
                if probe.is_expired(&now, current_version) {
                    return Err(bad(format!(
                        "Ghostex is already on {current_version}; use a future release version for --for-release or use --until <YYYY-MM-DD>."
                    )));
                }
                Some(normalized)
            }
            None => None,
        };

        let replace_selectors = parse_selector_list(params.get("replaces"))?;
        let current_notes: Vec<CoordinatorMemoryNote> = store
            .notes
            .iter()
            .map(|r| CoordinatorMemoryNote {
                id: r.id.clone(),
                text: r.text.clone(),
                created_at: r.created_at.clone(),
                until: r.until.clone(),
                for_release: r.for_release.clone(),
            })
            .collect();

        if !replace_selectors.is_empty() {
            let mut indices: Vec<usize> = Vec::new();
            for sel in &replace_selectors {
                let idx = resolve_memory_selector(&current_notes, sel).ok_or_else(|| {
                    bad(format!(
                        "There is no shared note \"{sel}\". Run ghostex coordinator status memory to see shared note IDs (PM1, PM2, ...)."
                    ))
                })?;
                if !indices.contains(&idx) {
                    indices.push(idx);
                }
            }
            indices.sort_unstable();
            for &idx in &indices {
                info.replaced_notes.push(json!({
                    "id": store.notes[idx].id,
                    "number": idx + 1,
                    "text": store.notes[idx].text,
                }));
            }
            let insert_at = indices[0];
            for &idx in indices.iter().rev() {
                store.notes.remove(idx);
            }
            let existing_idx = store
                .notes
                .iter()
                .position(|existing| existing.text.eq_ignore_ascii_case(&note));
            let final_idx = if let Some(idx) = existing_idx {
                if until.is_some() {
                    store.notes[idx].until = until.clone();
                }
                if for_release.is_some() {
                    store.notes[idx].for_release = for_release.clone();
                }
                idx
            } else {
                store.next_id = store.next_id.saturating_add(1).max(1);
                let pos = insert_at.min(store.notes.len());
                store.notes.insert(
                    pos,
                    StoredSharedNote {
                        id: format!("PM{}", store.next_id),
                        text: note.clone(),
                        created_at: now.clone(),
                        until: until.clone(),
                        for_release: for_release.clone(),
                    },
                );
                pos
            };
            info.saved_id = Some(store.notes[final_idx].id.clone());
            info.saved_number = Some(final_idx + 1);
        } else {
            let existing_idx = store
                .notes
                .iter()
                .position(|existing| existing.text.eq_ignore_ascii_case(&note));
            let final_idx = if let Some(idx) = existing_idx {
                if until.is_some() {
                    store.notes[idx].until = until.clone();
                }
                if for_release.is_some() {
                    store.notes[idx].for_release = for_release.clone();
                }
                idx
            } else {
                if store.notes.len() >= PROJECT_SHARED_MEMORY_MAX_NOTES {
                    return Err(bad(format!(
                        "Shared project memory holds {PROJECT_SHARED_MEMORY_MAX_NOTES} notes. Replace an older note with `--shared --replaces PM<n>` or forget one first."
                    )));
                }
                store.next_id = store.next_id.saturating_add(1).max(1);
                store.notes.push(StoredSharedNote {
                    id: format!("PM{}", store.next_id),
                    text: note.clone(),
                    created_at: now,
                    until: until.clone(),
                    for_release: for_release.clone(),
                });
                store.notes.len() - 1
            };
            info.saved_id = Some(store.notes[final_idx].id.clone());
            info.saved_number = Some(final_idx + 1);
        }

        let updated_notes: Vec<CoordinatorMemoryNote> = store
            .notes
            .iter()
            .map(|r| CoordinatorMemoryNote {
                id: r.id.clone(),
                text: r.text.clone(),
                created_at: r.created_at.clone(),
                until: r.until.clone(),
                for_release: r.for_release.clone(),
            })
            .collect();
        info.overlapping_notes = super::endpoint::find_overlapping_notes_for(
            &updated_notes,
            &note,
            info.saved_number.map(|n| n - 1),
        );
        info.bloat_warning = memory_bloat_warning(&updated_notes);
        info.release_hint = memory_release_hint(&note, until.as_deref(), for_release.as_deref());
        info.standing_rule_hint = memory_standing_rule_hint(&note);
    }

    if let Some(forget_val) = params.get("forget") {
        let sel = match forget_val {
            Value::Number(n) => n.as_u64().map(|v| v.to_string()),
            Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            _ => None,
        };
        if let Some(sel) = sel {
            let current_notes: Vec<CoordinatorMemoryNote> = store
                .notes
                .iter()
                .map(|r| CoordinatorMemoryNote {
                    id: r.id.clone(),
                    text: r.text.clone(),
                    created_at: r.created_at.clone(),
                    until: r.until.clone(),
                    for_release: r.for_release.clone(),
                })
                .collect();
            let idx = resolve_memory_selector(&current_notes, &sel).ok_or_else(|| {
                bad(format!(
                    "There is no shared note \"{sel}\". Run ghostex coordinator status memory to see shared note IDs (PM1, PM2, ...)."
                ))
            })?;
            store.notes.remove(idx);
        }
    }

    write_memory_store(db, project_id, &store)?;
    Ok((read_shared_memory(db, project_id), info))
}

fn parse_selector_list(raw: Option<&Value>) -> Result<Vec<String>, Error> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    match raw {
        Value::Number(n) => {
            let v = n
                .as_u64()
                .filter(|v| *v > 0)
                .ok_or_else(|| bad("--replaces needs a positive note number or ID."))?;
            out.push(v.to_string());
        }
        Value::String(s) => {
            for part in s.split(',') {
                let trimmed = part.trim();
                if !trimmed.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
                    out.push(trimmed.to_string());
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                let s = match item {
                    Value::Number(n) => n.as_u64().filter(|v| *v > 0).map(|v| v.to_string()),
                    Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
                    _ => None,
                }
                .ok_or_else(|| bad("--replaces needs note numbers or IDs (such as M3 or PM1)."))?;
                if !out.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                    out.push(s);
                }
            }
        }
        Value::Null => {}
        _ => return Err(bad("--replaces needs a note ID/number or list.")),
    }
    Ok(out)
}

// ---- Project-shared Standing Rules (`PSR1`, `PSR2`, ...) -----------------------------------

pub fn read_shared_standing_rules(db: &Connection, project_id: &str) -> Vec<StandingRule> {
    read_rules_store(db, project_id).rules
}

pub fn active_shared_standing_rules(db: &Connection, project_id: &str) -> Vec<StandingRule> {
    read_rules_store(db, project_id)
        .rules
        .into_iter()
        .filter(|r| r.confirmed)
        .collect()
}

pub fn is_pending_shared_confirm_tag(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
) -> bool {
    let tag_upper = tag.trim().to_ascii_uppercase();
    if tag_upper.is_empty() {
        return false;
    }
    read_rules_store(db, project_id).rules.iter().any(|r| {
        !r.confirmed
            && r.confirm_tag.eq_ignore_ascii_case(&tag_upper)
            && (r.confirm_session_id.is_empty() || r.confirm_session_id == session_id)
    })
}

pub fn sanitize_agent_proposed_shared_rules(
    db: &Connection,
    project_id: &str,
    proposed: &mut [StandingRule],
) {
    let existing = read_rules_store(db, project_id).rules;
    for rule in proposed.iter_mut() {
        let matched = existing.iter().find(|e| {
            (!rule.id.trim().is_empty() && e.id.eq_ignore_ascii_case(rule.id.trim()))
                || (e.when == rule.when && e.text.eq_ignore_ascii_case(rule.text.trim()))
        });
        match matched {
            Some(prev) if !prev.confirmed => {
                rule.confirmed = false;
                rule.confirm_tag = prev.confirm_tag.clone();
                rule.confirm_session_id = prev.confirm_session_id.clone();
                rule.confirmed_at.clear();
            }
            Some(prev)
                if prev.when == rule.when && prev.text.eq_ignore_ascii_case(rule.text.trim()) =>
            {
                rule.confirmed = prev.confirmed;
                rule.confirm_tag = prev.confirm_tag.clone();
                rule.confirm_session_id = prev.confirm_session_id.clone();
                rule.confirmed_at = prev.confirmed_at.clone();
            }
            _ => {
                // Any agent-proposed project-wide shared standing rule affects every coordinator
                // in the project and must await explicit owner confirmation.
                rule.confirmed = false;
                rule.confirm_tag.clear();
                rule.confirm_session_id.clear();
                rule.confirmed_at.clear();
            }
        }
    }
}

pub fn save_owner_shared_standing_rules(
    db: &Connection,
    project_id: &str,
    incoming: Vec<StandingRule>,
    from_proposal: bool,
) -> Result<(Vec<StandingRule>, Vec<String>), Error> {
    if project_id.trim().is_empty() {
        return Err(bad("Project ID is required to save shared standing rules."));
    }
    let mut store = read_rules_store(db, project_id);
    let old_rules = store.rules.clone();
    let now = now_iso();
    let mut next_rules: Vec<StandingRule> = Vec::new();
    let mut kept_pending_tags: std::collections::HashSet<String> = std::collections::HashSet::new();
    for raw in incoming {
        let trimmed = raw.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().count() > MAX_STANDING_RULE_CHARS {
            return Err(bad(format!(
                "Keep each shared standing rule under {MAX_STANDING_RULE_CHARS} characters."
            )));
        }
        if next_rules
            .iter()
            .any(|e| e.when == raw.when && e.text.eq_ignore_ascii_case(&trimmed))
        {
            continue;
        }
        let existing_match = if !raw.id.trim().is_empty() {
            old_rules
                .iter()
                .find(|e| e.id.eq_ignore_ascii_case(raw.id.trim()))
        } else {
            old_rules
                .iter()
                .find(|e| e.when == raw.when && e.text.eq_ignore_ascii_case(&trimmed))
        };
        let id = if let Some(prev) = existing_match {
            prev.id.clone()
        } else if raw.id.trim().is_empty() {
            store.next_id = store.next_id.saturating_add(1).max(1);
            format!("PSR{}", store.next_id)
        } else {
            let clean_id = raw.id.trim().to_ascii_uppercase();
            if let Some(num) = clean_id
                .strip_prefix("PSR")
                .and_then(|n| n.parse::<u64>().ok())
            {
                store.next_id = store.next_id.max(num);
            }
            clean_id
        };
        let created_at = if let Some(prev) = existing_match {
            if prev.created_at.trim().is_empty() {
                now.clone()
            } else {
                prev.created_at.clone()
            }
        } else if raw.created_at.trim().is_empty() {
            now.clone()
        } else {
            raw.created_at
        };
        let unchanged_pending = existing_match.is_some_and(|prev| {
            !prev.confirmed
                && prev.when == raw.when
                && prev.text.eq_ignore_ascii_case(&trimmed)
                && !raw.confirmed
        });
        let proposal_unconfirmed_new = from_proposal && existing_match.is_none() && !raw.confirmed;
        if unchanged_pending {
            let tag = existing_match
                .map(|prev| prev.confirm_tag.clone())
                .unwrap_or_default();
            let confirm_session_id = existing_match
                .map(|prev| prev.confirm_session_id.clone())
                .unwrap_or_default();
            if !tag.is_empty() {
                kept_pending_tags.insert(tag.to_ascii_uppercase());
            }
            next_rules.push(StandingRule {
                id,
                when: raw.when,
                text: trimmed,
                confirmed: false,
                confirm_tag: tag,
                confirm_session_id,
                created_at,
                confirmed_at: String::new(),
            });
        } else if proposal_unconfirmed_new {
            next_rules.push(StandingRule {
                id,
                when: raw.when,
                text: trimmed,
                confirmed: false,
                confirm_tag: String::new(),
                confirm_session_id: String::new(),
                created_at,
                confirmed_at: String::new(),
            });
        } else {
            let confirmed_at = existing_match
                .filter(|prev| prev.confirmed && !prev.confirmed_at.trim().is_empty())
                .map(|prev| prev.confirmed_at.clone())
                .unwrap_or_else(|| now.clone());
            next_rules.push(StandingRule {
                id,
                when: raw.when,
                text: trimmed,
                confirmed: true,
                confirm_tag: String::new(),
                confirm_session_id: String::new(),
                created_at,
                confirmed_at,
            });
        }
    }
    if next_rules.len() > MAX_STANDING_RULES {
        return Err(bad(format!(
            "At most {MAX_STANDING_RULES} shared standing rules are allowed per project."
        )));
    }
    let stale_confirm_tags: Vec<String> = old_rules
        .iter()
        .filter(|r| !r.confirmed && !r.confirm_tag.is_empty())
        .filter(|r| !kept_pending_tags.contains(&r.confirm_tag.to_ascii_uppercase()))
        .map(|r| r.confirm_tag.clone())
        .collect();
    store.rules = next_rules.clone();
    write_rules_store(db, project_id, &store)?;
    Ok((next_rules, stale_confirm_tags))
}

pub fn add_shared_standing_rule(
    db: &Connection,
    project_id: &str,
    when: RuleTrigger,
    raw_text: &str,
    owner_caller: bool,
) -> Result<(StandingRule, bool), Error> {
    if project_id.trim().is_empty() {
        return Err(bad("Project ID is required for shared standing rules."));
    }
    let text = raw_text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(bad("Write the standing rule text."));
    }
    if text.chars().count() > MAX_STANDING_RULE_CHARS {
        return Err(bad(format!(
            "Keep each standing rule under {MAX_STANDING_RULE_CHARS} characters."
        )));
    }
    let mut store = read_rules_store(db, project_id);
    if let Some(existing) = store
        .rules
        .iter()
        .find(|r| r.when == when && r.text.eq_ignore_ascii_case(&text))
    {
        return Ok((existing.clone(), !existing.confirmed));
    }
    if store.rules.len() >= MAX_STANDING_RULES {
        return Err(bad(format!(
            "At most {MAX_STANDING_RULES} shared standing rules are allowed per project."
        )));
    }
    // All agent-proposed project-shared standing rules require explicit owner confirmation
    // because they apply across every coordinator in the project (not just the calling session).
    let needs_confirm = !owner_caller;
    store.next_id = store.next_id.saturating_add(1).max(1);
    let now = now_iso();
    let rule = StandingRule {
        id: format!("PSR{}", store.next_id),
        when,
        text,
        confirmed: !needs_confirm,
        confirm_tag: String::new(),
        confirm_session_id: String::new(),
        created_at: now.clone(),
        confirmed_at: if needs_confirm { String::new() } else { now },
    };
    store.rules.push(rule.clone());
    write_rules_store(db, project_id, &store)?;
    Ok((rule, needs_confirm))
}

pub fn attach_shared_confirm_tag(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    rule_id: &str,
    tag: &str,
) {
    let _ = super::playbook::in_write_transaction(db, |db| {
        let mut store = read_rules_store(db, project_id);
        if let Some(rule) = store
            .rules
            .iter_mut()
            .find(|r| r.id.eq_ignore_ascii_case(rule_id))
        {
            rule.confirm_tag = tag.to_ascii_uppercase();
            rule.confirm_session_id = session_id.to_string();
            write_rules_store(db, project_id, &store)?;
        }
        Ok(())
    });
}

pub fn remove_shared_standing_rule(
    db: &Connection,
    project_id: &str,
    selector: &str,
    owner_caller: bool,
) -> Result<Option<StandingRule>, Error> {
    let sel = selector.trim();
    if sel.is_empty() {
        return Err(bad(
            "Name the shared standing rule ID to remove (for example PSR1).",
        ));
    }
    let mut store = read_rules_store(db, project_id);
    let pos = store
        .rules
        .iter()
        .position(|r| r.id.eq_ignore_ascii_case(sel))
        .or_else(|| {
            sel.parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .filter(|idx| *idx < store.rules.len())
        });
    let Some(idx) = pos else {
        return Ok(None);
    };
    if store.rules[idx].confirmed && !owner_caller {
        return Err(Error {
            code: "forbidden",
            message: "Only the user can remove an active shared standing rule. Ask the user or edit it in Control panel > Memory.".to_string(),
        });
    }
    let removed = store.rules.remove(idx);
    write_rules_store(db, project_id, &store)?;
    Ok(Some(removed))
}

pub fn handle_shared_confirm_answer(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
    outcome: &str,
    answer: &str,
    owner_caller: bool,
) -> Option<(String, bool)> {
    let tag_upper = tag.trim().to_ascii_uppercase();
    if tag_upper.is_empty() {
        return None;
    }
    let ans_lower = answer.trim().to_ascii_lowercase();
    let wants_confirm = outcome == "answered"
        && (ans_lower.starts_with("confirm")
            || ans_lower.starts_with("approve")
            || ans_lower.starts_with("yes")
            || ans_lower == "ok"
            || ans_lower == "done");
    if wants_confirm && !owner_caller {
        return None;
    }
    super::playbook::in_write_transaction(db, |db| {
        let mut store = read_rules_store(db, project_id);
        let Some(idx) = store.rules.iter().position(|r| {
            !r.confirmed
                && r.confirm_tag.eq_ignore_ascii_case(&tag_upper)
                && (r.confirm_session_id.is_empty() || r.confirm_session_id == session_id)
        }) else {
            return Ok(None);
        };
        let confirmed = wants_confirm && owner_caller;
        let rule_id = store.rules[idx].id.clone();
        if confirmed {
            store.rules[idx].confirmed = true;
            store.rules[idx].confirm_tag.clear();
            store.rules[idx].confirm_session_id.clear();
            store.rules[idx].confirmed_at = now_iso();
        } else {
            store.rules.remove(idx);
        }
        write_rules_store(db, project_id, &store)?;
        Ok(Some((rule_id, confirmed)))
    })
    .ok()
    .flatten()
}

pub fn restore_rejected_shared_rule(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
    when: RuleTrigger,
    clean_text: String,
) -> bool {
    let tag_upper = tag.trim().to_ascii_uppercase();
    if project_id.trim().is_empty() || tag_upper.is_empty() {
        return false;
    }
    super::playbook::in_write_transaction(db, |db| {
        let mut store = read_rules_store(db, project_id);
        if store.rules.iter().any(|r| {
            (r.confirm_tag.eq_ignore_ascii_case(&tag_upper)
                && (r.confirm_session_id.is_empty() || r.confirm_session_id == session_id))
                || (r.when == when && r.text.eq_ignore_ascii_case(&clean_text))
        }) {
            return Ok(false);
        }
        if store.rules.len() >= MAX_STANDING_RULES {
            return Ok(false);
        }
        store.next_id = store.next_id.saturating_add(1).max(1);
        store.rules.push(StandingRule {
            id: format!("PSR{}", store.next_id),
            when,
            text: clean_text,
            confirmed: false,
            confirm_tag: tag_upper,
            confirm_session_id: session_id.to_string(),
            created_at: now_iso(),
            confirmed_at: String::new(),
        });
        write_rules_store(db, project_id, &store)?;
        Ok(true)
    })
    .unwrap_or(false)
}

/// Renders active shared project standing rules and memory notes for Day-1 `coordinator guide`
/// output (without mutating the playbook hash) so a new coordinator in the project never starts
/// blind (MEM-1).
pub fn shared_project_context_block(db: &Connection, project_id: &str) -> Option<String> {
    let rules = active_shared_standing_rules(db, project_id);
    let notes = read_shared_memory(db, project_id);
    if rules.is_empty() && notes.is_empty() {
        return None;
    }
    let mut lines = vec!["## Shared across this project".to_string()];
    if !rules.is_empty() {
        lines.push("\nShared standing rules:".to_string());
        for rule in &rules {
            lines.push(format!(
                "- [{} | {}] {}",
                rule.id,
                rule.when.label(),
                rule.text
            ));
        }
    }
    if !notes.is_empty() {
        lines.push("\nShared project memory:".to_string());
        for note in &notes {
            let id = if note.id.is_empty() {
                "PM".to_string()
            } else {
                note.id.clone()
            };
            lines.push(format!("- [{id}] {}", note.text.trim()));
        }
    }
    Some(lines.join("\n"))
}
