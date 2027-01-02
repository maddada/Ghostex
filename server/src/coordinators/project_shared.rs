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

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::playbook::{digest, in_write_transaction, write_metadata};
use super::records::{
    memory_bloat_warning, memory_release_hint, memory_standing_rule_hint, now_iso,
    resolve_memory_selector, sql_error, CoordinatorMemoryNote, COORDINATOR_MEMORY_NOTE_MAX_CHARS,
};
use super::standing_rules::{
    RuleTrigger, StandingRule, MAX_STANDING_RULES, MAX_STANDING_RULE_CHARS,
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

fn read_raw_metadata_strict(db: &Connection, key: &str) -> Result<Option<Value>, Error> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(sql_error)?;
    let Some(text) = raw else {
        return Ok(None);
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let val: Value = serde_json::from_str(&text).map_err(|err| {
        Error::corrupt_state(format!(
            "Stored shared project data ({key}) could not be parsed ({err}); refusing to overwrite it."
        ))
    })?;
    if !val.is_object() {
        return Err(Error::corrupt_state(format!(
            "Stored shared project data ({key}) is not a JSON object; refusing to overwrite it."
        )));
    }
    Ok(Some(val))
}

fn read_memory_store_strict(db: &Connection, project_id: &str) -> Result<SharedMemoryStore, Error> {
    if project_id.trim().is_empty() {
        return Ok(SharedMemoryStore::default());
    }
    let key = memory_storage_key(project_id);
    let Some(val) = read_raw_metadata_strict(db, &key)? else {
        return Ok(SharedMemoryStore::default());
    };
    let mut store = serde_json::from_value::<SharedMemoryStore>(val).map_err(|err| {
        Error::corrupt_state(format!(
            "Stored shared project memory ({key}) has an invalid schema ({err}); refusing to overwrite it."
        ))
    })?;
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
    Ok(store)
}

fn read_memory_store(db: &Connection, project_id: &str) -> SharedMemoryStore {
    read_memory_store_strict(db, project_id).unwrap_or_default()
}

fn store_notes_to_memory(store: &SharedMemoryStore) -> Vec<CoordinatorMemoryNote> {
    store
        .notes
        .iter()
        .map(|row| CoordinatorMemoryNote {
            id: row.id.clone(),
            text: row.text.clone(),
            created_at: row.created_at.clone(),
            until: row.until.clone(),
            for_release: row.for_release.clone(),
        })
        .collect()
}

fn write_memory_store(
    db: &Connection,
    project_id: &str,
    store: &SharedMemoryStore,
) -> Result<(), Error> {
    write_metadata(db, &memory_storage_key(project_id), &json!(store))
}

fn read_rules_store_strict(db: &Connection, project_id: &str) -> Result<SharedRulesStore, Error> {
    if project_id.trim().is_empty() {
        return Ok(SharedRulesStore::default());
    }
    let key = rules_storage_key(project_id);
    let Some(val) = read_raw_metadata_strict(db, &key)? else {
        return Ok(SharedRulesStore::default());
    };
    serde_json::from_value::<SharedRulesStore>(val).map_err(|err| {
        Error::corrupt_state(format!(
            "Stored shared standing rules ({key}) have an invalid schema ({err}); refusing to overwrite it."
        ))
    })
}

fn read_rules_store(db: &Connection, project_id: &str) -> SharedRulesStore {
    read_rules_store_strict(db, project_id).unwrap_or_default()
}

/// Deterministic optimistic-concurrency revision hash for a shared memory note list.
pub fn shared_memory_revision_of(notes: &[CoordinatorMemoryNote]) -> String {
    digest(&shared_memory_value(notes).to_string())
}

/// Deterministic optimistic-concurrency revision hash for a project's stored shared memory.
pub fn shared_memory_revision(db: &Connection, project_id: &str) -> String {
    shared_memory_revision_of(&read_shared_memory(db, project_id))
}

/// Deterministic optimistic-concurrency revision hash for a shared standing rules list.
pub fn shared_rules_revision_of(rules: &[StandingRule]) -> String {
    digest(&json!(rules).to_string())
}

/// Deterministic optimistic-concurrency revision hash for a project's stored shared standing rules.
pub fn shared_rules_revision(db: &Connection, project_id: &str) -> String {
    shared_rules_revision_of(&read_shared_standing_rules(db, project_id))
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
    Ok(save_owner_shared_memory_checked(db, project_id, incoming, None)?.0)
}

/// Transactional, fail-closed variant of [`save_owner_shared_memory`] with optional optimistic
/// concurrency checking (`expected_revision`) so mobile/full-list saves never overwrite notes
/// added concurrently by another coordinator. Returns `(saved_notes, next_revision)`.
pub fn save_owner_shared_memory_checked(
    db: &Connection,
    project_id: &str,
    incoming: &[String],
    expected_revision: Option<&str>,
) -> Result<(Vec<CoordinatorMemoryNote>, String), Error> {
    if project_id.trim().is_empty() {
        return Err(bad("Project ID is required to save shared memory."));
    }
    in_write_transaction(db, |db| {
        let mut store = read_memory_store_strict(db, project_id)?;
        if let Some(expected) = expected_revision.map(str::trim).filter(|s| !s.is_empty()) {
            let current_rev = shared_memory_revision_of(&store_notes_to_memory(&store));
            if expected != current_rev {
                return Err(bad(
                    "Shared project memory changed while you were editing. Reload and try again.",
                ));
            }
        }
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
        let saved = store_notes_to_memory(&store);
        let rev = shared_memory_revision_of(&saved);
        Ok((saved, rev))
    })
}

/// Outcome metadata from updating shared project memory via `/api/updateCoordinator` (`shared: true`).
#[derive(Debug, Default)]
pub struct SharedMemoryUpdateInfo {
    pub saved_id: Option<String>,
    pub saved_number: Option<usize>,
    pub removed_note: Option<Value>,
    pub replaced_notes: Vec<Value>,
    pub overlapping_notes: Vec<Value>,
    pub bloat_warning: Option<String>,
    pub release_hint: Option<String>,
    pub standing_rule_hint: Option<String>,
}

/// Applies `remember`, `forget`, `replaces`, `until`, `forRelease`, or `memory` onto the project's
/// shared memory store inside one serialized SQLite write transaction.
pub fn apply_shared_memory_update(
    db: &Connection,
    project_id: &str,
    params: &Map<String, Value>,
) -> Result<(Vec<CoordinatorMemoryNote>, SharedMemoryUpdateInfo), Error> {
    if project_id.trim().is_empty() {
        return Err(bad("Project ID is required for shared project memory."));
    }
    in_write_transaction(db, |db| {
        let mut store = read_memory_store_strict(db, project_id)?;
        let mut info = SharedMemoryUpdateInfo::default();

        if let Some(notes) = params.get("memory").and_then(Value::as_array) {
            let strings: Vec<String> = notes
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let expected_rev = params
                .get("expectedSharedMemoryRevision")
                .or_else(|| params.get("sharedMemoryRevision"))
                .and_then(Value::as_str);
            let (saved, _) =
                save_owner_shared_memory_checked(db, project_id, &strings, expected_rev)?;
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
            let current_notes = store_notes_to_memory(&store);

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

            let updated_notes = store_notes_to_memory(&store);
            info.overlapping_notes = super::endpoint::find_overlapping_notes_for(
                &updated_notes,
                &note,
                info.saved_number.map(|n| n - 1),
            );
            info.bloat_warning = memory_bloat_warning(&updated_notes);
            info.release_hint =
                memory_release_hint(&note, until.as_deref(), for_release.as_deref());
            info.standing_rule_hint = memory_standing_rule_hint(&note);
        }

        if let Some(forget_val) = params.get("forget") {
            let sel = match forget_val {
                Value::Number(n) => n.as_u64().map(|v| v.to_string()),
                Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
                _ => None,
            };
            if let Some(sel) = sel {
                let current_notes = store_notes_to_memory(&store);
                let idx = resolve_memory_selector(&current_notes, &sel).ok_or_else(|| {
                    bad(format!(
                        "There is no shared note \"{sel}\". Run ghostex coordinator status memory to see shared note IDs (PM1, PM2, ...)."
                    ))
                })?;
                let removed = store.notes.remove(idx);
                info.removed_note = Some(json!({
                    "id": removed.id,
                    "text": removed.text,
                }));
            }
        }

        write_memory_store(db, project_id, &store)?;
        Ok((store_notes_to_memory(&store), info))
    })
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

/// As [`read_shared_standing_rules`], but one that can't be read is an error, not an empty list.
pub fn try_read_shared_standing_rules(
    db: &Connection,
    project_id: &str,
) -> Result<Vec<StandingRule>, Error> {
    Ok(read_rules_store_strict(db, project_id)?.rules)
}

/// As [`read_shared_memory`], but one that can't be read is an error, not an empty list.
pub fn try_read_shared_memory(
    db: &Connection,
    project_id: &str,
) -> Result<Vec<CoordinatorMemoryNote>, Error> {
    let store = read_memory_store_strict(db, project_id)?;
    Ok(store_notes_to_memory(&store))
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
) -> Result<(Vec<StandingRule>, Vec<(String, String)>), Error> {
    let (rules, stale, _) =
        save_owner_shared_standing_rules_checked(db, project_id, incoming, from_proposal, None)?;
    Ok((rules, stale))
}

/// Transactional, fail-closed save for owner-submitted shared standing rules with optional
/// optimistic concurrency check (`expected_revision`). Returns
/// `(saved_rules, stale_confirm_tags_with_session_id, next_revision)`.
pub fn save_owner_shared_standing_rules_checked(
    db: &Connection,
    project_id: &str,
    incoming: Vec<StandingRule>,
    from_proposal: bool,
    expected_revision: Option<&str>,
) -> Result<(Vec<StandingRule>, Vec<(String, String)>, String), Error> {
    if project_id.trim().is_empty() {
        return Err(bad("Project ID is required to save shared standing rules."));
    }
    in_write_transaction(db, |db| {
        let mut store = read_rules_store_strict(db, project_id)?;
        if let Some(expected) = expected_revision.map(str::trim).filter(|s| !s.is_empty()) {
            let current_rev = shared_rules_revision_of(&store.rules);
            if expected != current_rev {
                return Err(bad(
                    "Shared standing rules changed while you were editing. Reload and try again.",
                ));
            }
        }
        let old_rules = store.rules.clone();
        let now = now_iso();
        let mut next_rules: Vec<StandingRule> = Vec::new();
        let mut kept_pending_tags: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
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
            let proposal_unconfirmed_new =
                from_proposal && existing_match.is_none() && !raw.confirmed;
            if unchanged_pending {
                let tag = existing_match
                    .map(|prev| prev.confirm_tag.clone())
                    .unwrap_or_default();
                let confirm_session_id = existing_match
                    .map(|prev| prev.confirm_session_id.clone())
                    .unwrap_or_default();
                if !tag.is_empty() {
                    kept_pending_tags
                        .insert((tag.to_ascii_uppercase(), confirm_session_id.clone()));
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
        let stale_confirm_tags: Vec<(String, String)> = old_rules
            .iter()
            .filter(|r| !r.confirmed && !r.confirm_tag.is_empty())
            .filter(|r| {
                !kept_pending_tags.contains(&(
                    r.confirm_tag.to_ascii_uppercase(),
                    r.confirm_session_id.clone(),
                ))
            })
            .map(|r| (r.confirm_tag.clone(), r.confirm_session_id.clone()))
            .collect();
        store.rules = next_rules.clone();
        write_rules_store(db, project_id, &store)?;
        let next_rev = shared_rules_revision_of(&next_rules);
        Ok((next_rules, stale_confirm_tags, next_rev))
    })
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
    in_write_transaction(db, |db| {
        let mut store = read_rules_store_strict(db, project_id)?;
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
    })
}

pub fn attach_shared_confirm_tag(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    rule_id: &str,
    tag: &str,
) {
    let _ = in_write_transaction(db, |db| {
        let mut store = read_rules_store_strict(db, project_id)?;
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
    in_write_transaction(db, |db| {
        let mut store = read_rules_store_strict(db, project_id)?;
        let pos = store
            .rules
            .iter()
            .position(|r| r.id.eq_ignore_ascii_case(sel))
            .or_else(|| {
                let num = sel.parse::<usize>().ok().filter(|n| *n > 0)?;
                if store.rules.iter().any(|r| !r.id.trim().is_empty()) {
                    let psr = format!("PSR{num}");
                    store
                        .rules
                        .iter()
                        .position(|r| r.id.eq_ignore_ascii_case(&psr))
                } else {
                    num.checked_sub(1).filter(|idx| *idx < store.rules.len())
                }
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
    })
}

pub fn handle_shared_confirm_answer(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
    outcome: &str,
    answer: &str,
    note: &str,
    owner_caller: bool,
) -> Option<(String, bool)> {
    let tag_upper = tag.trim().to_ascii_uppercase();
    if tag_upper.is_empty() {
        return None;
    }
    let wants_confirm = super::standing_rules::confirms_rule(outcome, answer, note);
    if wants_confirm && !owner_caller {
        return None;
    }
    in_write_transaction(db, |db| {
        let mut store = read_rules_store_strict(db, project_id)?;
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
            let asked = (project_id.to_string(), session_id.to_string());
            // The rule counts also when Latest changes can't list it.
            let _ = super::control::note_kept_rule(db, &asked, &store.rules[idx], true);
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
    in_write_transaction(db, |db| {
        let mut store = read_rules_store_strict(db, project_id)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> Connection {
        let conn = Connection::open_in_memory().expect("in-memory sqlite");
        conn.execute_batch(
            "CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL, updatedAt TEXT NOT NULL);",
        )
        .expect("metadata table");
        conn
    }

    #[test]
    fn shared_rules_owner_only_confirm_and_chat_binding() {
        let db = test_db();
        let pid = "Pshared";
        // Agent-proposed shared rule ALWAYS requires owner confirmation (even Always style habit).
        let (rule, needs_confirm) = add_shared_standing_rule(
            &db,
            pid,
            RuleTrigger::Always,
            "Keep summaries concise",
            false,
        )
        .expect("add shared rule");
        assert!(needs_confirm);
        assert!(!rule.confirmed);
        assert!(active_shared_standing_rules(&db, pid).is_empty());

        // Bind confirm card Q12 to originating session A.
        attach_shared_confirm_tag(&db, pid, "sess-a", &rule.id, "Q12");
        assert!(is_pending_shared_confirm_tag(&db, pid, "sess-a", "Q12"));
        assert!(!is_pending_shared_confirm_tag(&db, pid, "sess-b", "Q12"));

        // Non-owner cannot confirm even in session A.
        assert_eq!(
            handle_shared_confirm_answer(
                &db,
                pid,
                "sess-a",
                "Q12",
                "answered",
                "Confirm rule",
                "",
                false,
            ),
            None
        );
        assert!(active_shared_standing_rules(&db, pid).is_empty());

        // Owner answering Q12 in a DIFFERENT session B cannot confirm session A's card.
        assert_eq!(
            handle_shared_confirm_answer(
                &db,
                pid,
                "sess-b",
                "Q12",
                "answered",
                "Confirm rule",
                "",
                true,
            ),
            None
        );
        assert!(active_shared_standing_rules(&db, pid).is_empty());

        // Unchanged pending rule stays pending on owner save (B2), preserving tag + confirmSessionId.
        let current = read_shared_standing_rules(&db, pid);
        let (saved, stale) =
            save_owner_shared_standing_rules(&db, pid, current.clone(), true).expect("apply");
        assert_eq!(saved.len(), 1);
        assert!(!saved[0].confirmed);
        assert_eq!(saved[0].confirm_tag, "Q12");
        assert_eq!(saved[0].confirm_session_id, "sess-a");
        assert!(stale.is_empty());

        // Removing the pending rule from another coordinator's panel returns stale tag bound to sess-a.
        let (empty, stale_after_remove) =
            save_owner_shared_standing_rules(&db, pid, vec![], false).expect("remove");
        assert!(empty.is_empty());
        assert_eq!(
            stale_after_remove,
            vec![("Q12".to_string(), "sess-a".to_string())]
        );

        // Restore via Inbox Undo in sess-a and confirm as owner in sess-a.
        assert!(restore_rejected_shared_rule(
            &db,
            pid,
            "sess-a",
            "Q12",
            RuleTrigger::Always,
            "Keep summaries concise".to_string(),
        ));
        let confirmed = handle_shared_confirm_answer(
            &db,
            pid,
            "sess-a",
            "Q12",
            "answered",
            "Confirm rule",
            "",
            true,
        );
        assert!(confirmed.is_some_and(|(_, active)| active));
        let active = active_shared_standing_rules(&db, pid);
        assert_eq!(active.len(), 1);

        // Agent cannot remove confirmed shared rule; owner can.
        let err = remove_shared_standing_rule(&db, pid, &active[0].id, false).unwrap_err();
        assert_eq!(err.code, "forbidden");
        let removed = remove_shared_standing_rule(&db, pid, &active[0].id, true)
            .expect("owner remove")
            .expect("removed rule");
        assert_eq!(removed.text, "Keep summaries concise");
    }

    #[test]
    fn shared_memory_corrupt_json_refuses_write_and_preserves_data() {
        let db = test_db();
        let pid = "Pcorrupt";
        let mem_key = memory_storage_key(pid);
        let bad_mem = r#"{"nextId":"oops","notes":[{"id":"PM1","text":"keep me"}]}"#;
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, '2026-12-29T00:00:00Z')",
            rusqlite::params![&mem_key, bad_mem],
        )
        .unwrap();
        let mut params = Map::new();
        params.insert("remember".into(), json!("new note"));
        let err = apply_shared_memory_update(&db, pid, &params).unwrap_err();
        assert_eq!(err.code, "corruptState");
        let still_there: String = db
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                [&mem_key],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(still_there, bad_mem);

        let rules_key = rules_storage_key(pid);
        let bad_rules = r#"{"nextId":"bad","rules":[{"id":"PSR1","text":"keep rule"}]}"#;
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, '2026-12-29T00:00:00Z')",
            rusqlite::params![&rules_key, bad_rules],
        )
        .unwrap();
        let err =
            add_shared_standing_rule(&db, pid, RuleTrigger::Always, "another", true).unwrap_err();
        assert_eq!(err.code, "corruptState");
        let still_rules: String = db
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                [&rules_key],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(still_rules, bad_rules);
    }

    #[test]
    fn shared_memory_and_rules_revision_checks_prevent_stale_overwrites() {
        let db = test_db();
        let pid = "Prev";
        let (notes1, rev1) = save_owner_shared_memory_checked(&db, pid, &["First".into()], None)
            .expect("initial save");
        assert_eq!(notes1.len(), 1);
        // Another coordinator adds a note concurrently.
        let mut p = Map::new();
        p.insert("remember".into(), json!("Added by coordinator B"));
        let _ = apply_shared_memory_update(&db, pid, &p).expect("coord B add");

        // Stale save with rev1 is refused without overwriting coord B's note.
        let err = save_owner_shared_memory_checked(
            &db,
            pid,
            &["First".into(), "Phone edit".into()],
            Some(&rev1),
        )
        .unwrap_err();
        assert!(err.message.contains("changed while you were editing"));
        assert_eq!(read_shared_memory(&db, pid).len(), 2);

        // Fresh revision succeeds.
        let fresh_rev = shared_memory_revision(&db, pid);
        let (saved, _) = save_owner_shared_memory_checked(
            &db,
            pid,
            &[
                "First".into(),
                "Added by coordinator B".into(),
                "Phone edit".into(),
            ],
            Some(&fresh_rev),
        )
        .expect("fresh save");
        assert_eq!(saved.len(), 3);

        // Same optimistic concurrency guard for shared standing rules.
        let (_, _, rrev1) = save_owner_shared_standing_rules_checked(
            &db,
            pid,
            vec![StandingRule {
                id: String::new(),
                when: RuleTrigger::Always,
                text: "Rule 1".into(),
                confirmed: true,
                ..Default::default()
            }],
            false,
            None,
        )
        .expect("rule 1");
        let _ = add_shared_standing_rule(&db, pid, RuleTrigger::Always, "Rule 2", true)
            .expect("rule 2");
        let err = save_owner_shared_standing_rules_checked(&db, pid, vec![], false, Some(&rrev1))
            .unwrap_err();
        assert!(err.message.contains("changed while you were editing"));
        assert_eq!(read_shared_standing_rules(&db, pid).len(), 2);
    }

    #[test]
    fn shared_memory_concurrent_transactions_preserve_all_notes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("shared.sqlite");
        {
            let conn = Connection::open(&db_path).expect("open init");
            conn.execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;
                 CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL, updatedAt TEXT NOT NULL);",
            )
            .unwrap();
        }
        let p1 = db_path.clone();
        let p2 = db_path.clone();
        let t1 = std::thread::spawn(move || {
            let conn = Connection::open(&p1).expect("conn 1");
            conn.execute_batch("PRAGMA busy_timeout=5000;").unwrap();
            for i in 0..15 {
                let mut params = Map::new();
                params.insert("remember".into(), json!(format!("worker A note {i}")));
                apply_shared_memory_update(&conn, "Pconc", &params).expect("write A");
            }
        });
        let t2 = std::thread::spawn(move || {
            let conn = Connection::open(&p2).expect("conn 2");
            conn.execute_batch("PRAGMA busy_timeout=5000;").unwrap();
            for i in 0..15 {
                let mut params = Map::new();
                params.insert("remember".into(), json!(format!("worker B note {i}")));
                apply_shared_memory_update(&conn, "Pconc", &params).expect("write B");
            }
        });
        t1.join().expect("join 1");
        t2.join().expect("join 2");
        let conn = Connection::open(&db_path).expect("verify");
        let notes = read_shared_memory(&conn, "Pconc");
        assert_eq!(notes.len(), 30, "expected all 30 concurrent shared notes");
    }
}
