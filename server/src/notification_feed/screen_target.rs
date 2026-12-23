//! Additive `screenTarget` metadata for notifications: remembers which desktop window or
//! typed Ghostex approval a notification points at so tapping it on the phone opens that
//! waiting window's fresh snapshot (or one-tap approval card) without putting pixels,
//! window titles or secrets into push payloads or SQLite.
//!
//! CDXC:RemoteScreen 2026-12-21 WHY: Live macOS `CGWindowID`s are ephemeral to the current
//! login session and invalid after a window closes or the computer restarts, so targets live
//! in a bounded in-memory side-table keyed by notification id and session id (zero SQLite
//! migrations, safe for go-back). We never guess a frontmost window: a `windowId` is only
//! marked `verified: true` when an explicit hook/tool/session metadata reported it.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::paths::GxserverPaths;
use crate::remote_screen::{remote_screen_enabled, windows};

const MAX_STORED_TARGETS: usize = 128;
const MAX_APP_NAME_CHARS: usize = 64;
const MAX_BUNDLE_ID_CHARS: usize = 128;

/// Allowed `screenTarget.reason` values.
pub(crate) const REASON_WAITING_WINDOW: &str = "waitingWindow";
pub(crate) const REASON_APPROVAL: &str = "approval";
pub(crate) const REASON_NEEDS_INPUT: &str = "needsInput";

/// Authenticated feed / server-side screen target for a notification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScreenTarget {
    /// `"waitingWindow"`, `"approval"`, or `"needsInput"`.
    pub(crate) reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) window_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) display_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) app_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bundle_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pid: Option<u32>,
    /// True only when a specific window was explicitly reported/proved (never guessed).
    #[serde(default)]
    pub(crate) verified: bool,
    /// Host notification-target setting value at event time: `"windowOnly"` (default) or `"fullDisplayZoom"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mode: Option<String>,
    /// True only when a live Ghostex hook-stored approval card is active on the session.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) has_typed_approval: bool,
}

/// Privacy-safe subset embedded in Expo push `data.screenTarget`: never carries pixels,
/// window titles, prompt text, tool summaries or secrets. Older phones ignore this field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PushScreenTarget {
    pub(crate) reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) window_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) display_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) app_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mode: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) has_typed_approval: bool,
}

impl ScreenTarget {
    /// Whether this target carries process or bundle identity pins sufficient to detect
    /// window-ID reuse across apps/processes.
    pub(crate) fn has_identity_pin(&self) -> bool {
        self.pid.is_some_and(|p| p > 0)
            || self
                .bundle_id
                .as_deref()
                .is_some_and(|b| !b.trim().is_empty())
    }

    pub(crate) fn to_push_target(&self) -> PushScreenTarget {
        PushScreenTarget {
            reason: self.reason.clone(),
            window_id: self.window_id,
            display_id: self.display_id,
            app_name: self.app_name.clone(),
            mode: self.mode.clone(),
            has_typed_approval: self.has_typed_approval,
        }
    }
}

#[derive(Clone, Debug)]
struct StoredTarget {
    session_id: String,
    todo_tag: Option<String>,
    recorded_at_ms: u64,
    target: ScreenTarget,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SyncResult {
    pub(crate) changed: bool,
    pub(crate) has_unread_notification: bool,
}

#[derive(Default)]
struct Store {
    by_notification: HashMap<String, StoredTarget>,
    latest_by_session: HashMap<String, String>,
    /// Waiting-window target queued for a session (such as a coordinator ask from a thread)
    /// before its next notification row is inserted, tied to its originating to-do tag.
    pending_by_session: HashMap<String, (Option<String>, ScreenTarget)>,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

fn with_store<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let store = guard.get_or_insert_with(Store::default);
    f(store)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn sanitize_single_line(raw: &str, max_chars: usize) -> Option<String> {
    let collapsed = raw
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() <= max_chars {
        Some(collapsed)
    } else {
        Some(collapsed.chars().take(max_chars).collect())
    }
}

fn sanitize_bundle_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_BUNDLE_ID_CHARS
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn sanitize_reason(raw: Option<&str>, fallback: &'static str) -> String {
    match raw.map(str::trim) {
        Some(REASON_WAITING_WINDOW) => REASON_WAITING_WINDOW.to_string(),
        Some(REASON_APPROVAL) => REASON_APPROVAL.to_string(),
        Some(REASON_NEEDS_INPUT) => REASON_NEEDS_INPUT.to_string(),
        _ => fallback.to_string(),
    }
}

/// Parses an explicit `screenTarget` JSON object from hook params or session metadata.
/// Returns `None` if no valid routing metadata (windowId, displayId, or waitingWindow reason)
/// is present.
pub(crate) fn parse_explicit_target(value: &Value) -> Option<ScreenTarget> {
    let obj = value.as_object()?;
    let window_id = obj
        .get("windowId")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0);
    let display_id = obj
        .get("displayId")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    let app_name = obj
        .get("appName")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_single_line(s, MAX_APP_NAME_CHARS));
    let bundle_id = obj
        .get("bundleId")
        .and_then(Value::as_str)
        .and_then(sanitize_bundle_id);
    let pid = obj
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0);
    let raw_reason = obj.get("reason").and_then(Value::as_str);
    if window_id.is_none() && display_id.is_none() && raw_reason != Some(REASON_WAITING_WINDOW) {
        return None;
    }
    let reason = sanitize_reason(
        raw_reason,
        if window_id.is_some() {
            REASON_WAITING_WINDOW
        } else {
            REASON_NEEDS_INPUT
        },
    );
    Some(ScreenTarget {
        reason,
        window_id,
        display_id,
        app_name,
        bundle_id,
        pid,
        verified: window_id.is_some(),
        mode: None,
        has_typed_approval: false,
    })
}

/// Derives and records a `ScreenTarget` for a newly committed attention notification row.
/// Never guesses a frontmost OS window; only sets `windowId`/`verified: true` when explicitly
/// reported by the event or session metadata.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn record_from_attention(
    paths: &GxserverPaths,
    session: &Value,
    row: &Value,
    activity: &Map<String, Value>,
    params: &Map<String, Value>,
) -> Option<ScreenTarget> {
    record_from_attention_with_db(paths, None, session, row, activity, params)
}

pub(crate) fn record_from_attention_with_db(
    paths: &GxserverPaths,
    db: Option<&rusqlite::Connection>,
    session: &Value,
    row: &Value,
    _activity: &Map<String, Value>,
    params: &Map<String, Value>,
) -> Option<ScreenTarget> {
    let notification_id = row.get("id").and_then(Value::as_str)?.trim();
    let session_id = row.get("sessionId").and_then(Value::as_str)?.trim();
    let project_id = row
        .get("projectId")
        .and_then(Value::as_str)
        .or_else(|| session.get("projectId").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let kind = row.get("kind").and_then(Value::as_str).unwrap_or_default();
    if notification_id.is_empty() || session_id.is_empty() {
        return None;
    }

    let now_iso = crate::presentation::now_iso();
    let has_typed_approval =
        crate::session_approval::session_holds_approval_card(session, &now_iso);
    let remote_enabled = remote_screen_enabled(paths);
    let host_mode = remote_enabled.then(|| {
        windows::remote_screen_notification_target(paths)
            .as_str()
            .to_string()
    });

    let explicit = params.get("screenTarget").and_then(parse_explicit_target);

    // An approval card inside Ghostex keeps opening the chat where its buttons are, even if an
    // older window-linked to-do is still open on the session.
    // With Remote screen off, or on a "failed" row, the row opens the chat as before.
    let session_waiting_window: Option<(Option<String>, ScreenTarget)> = (!has_typed_approval
        && remote_enabled
        && kind != super::store::NOTIFICATION_FEED_KIND_FAILED)
        .then(|| {
            db.zip(project_id)
                .and_then(|(db, pid)| {
                    crate::session_needs_you::window::latest_active_window_target(
                        db, pid, session_id, session,
                    )
                })
                .or_else(|| {
                    crate::session_needs_you::NeedsYouRecord::of(session)
                        .latest_window_target_with_tag()
                        .map(|(tag, target)| (Some(tag), target))
                })
                .or_else(|| pending_for_session(session_id))
                .or_else(|| {
                    session
                        .pointer("/runtimeSettings/waitingScreenTarget")
                        .and_then(parse_explicit_target)
                        .map(|target| (None, target))
                })
        })
        .flatten();

    let (todo_tag, mut target) = if let Some(mut explicit) = explicit {
        explicit.has_typed_approval = has_typed_approval;
        explicit.mode = host_mode;
        (None, explicit)
    } else if has_typed_approval {
        (
            None,
            ScreenTarget {
                reason: REASON_APPROVAL.to_string(),
                window_id: None,
                display_id: None,
                app_name: None,
                bundle_id: None,
                pid: None,
                verified: false,
                mode: host_mode,
                has_typed_approval: true,
            },
        )
    } else if let Some((tag, mut waiting)) = session_waiting_window {
        waiting.has_typed_approval = false;
        waiting.mode = host_mode.or_else(|| {
            Some(
                windows::remote_screen_notification_target(paths)
                    .as_str()
                    .to_string(),
            )
        });
        (tag, waiting)
    } else if remote_enabled && kind == super::store::NOTIFICATION_FEED_KIND_NEEDS_INPUT {
        (
            None,
            ScreenTarget {
                reason: REASON_NEEDS_INPUT.to_string(),
                window_id: None,
                display_id: None,
                app_name: None,
                bundle_id: None,
                pid: None,
                verified: false,
                mode: host_mode,
                has_typed_approval: false,
            },
        )
    } else {
        return None;
    };

    // Never advertise a protected window ID if bundle_id is a known lock/auth bundle.
    if target
        .bundle_id
        .as_deref()
        .is_some_and(windows::is_protected_bundle_id)
    {
        target.window_id = None;
        target.verified = false;
    }

    record_target_with_tag(notification_id, session_id, todo_tag, target.clone());
    Some(target)
}

pub(crate) fn record_target(notification_id: &str, session_id: &str, target: ScreenTarget) {
    record_target_with_tag(notification_id, session_id, None, target);
}

pub(crate) fn record_target_with_tag(
    notification_id: &str,
    session_id: &str,
    todo_tag: Option<String>,
    target: ScreenTarget,
) {
    with_store(|store| {
        // Keep earlier notifications of `session_id` intact (e.g. two worker threads on one
        // coordinator each holding their own `--window` to-do); per-to-do lifecycle is managed
        // by `sync_session_targets` and bounded by `prune_store`.
        store
            .latest_by_session
            .insert(session_id.to_string(), notification_id.to_string());
        store.by_notification.insert(
            notification_id.to_string(),
            StoredTarget {
                session_id: session_id.to_string(),
                todo_tag,
                recorded_at_ms: now_ms(),
                target,
            },
        );
        prune_store(store);
    });
}

fn prune_store(store: &mut Store) {
    while store.by_notification.len() > MAX_STORED_TARGETS {
        let Some(oldest_key) = store
            .by_notification
            .iter()
            .min_by_key(|(_, entry)| entry.recorded_at_ms)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        if let Some(removed) = store.by_notification.remove(&oldest_key) {
            if store
                .latest_by_session
                .get(&removed.session_id)
                .is_some_and(|id| id == &oldest_key)
            {
                store.latest_by_session.remove(&removed.session_id);
            }
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn clear_for_session(session_id: &str) {
    with_store(|store| {
        if let Some(notif_id) = store.latest_by_session.remove(session_id) {
            store.by_notification.remove(&notif_id);
        }
        store
            .by_notification
            .retain(|_, entry| entry.session_id != session_id);
        store.pending_by_session.remove(session_id);
    });
}

/// Drops transient attention targets (approvals, plain needsInput, untagged hook targets) when
/// a session leaves attention, while keeping active to-do/work-ask waiting-window ties intact
/// (those are cleared when their owning to-do or work ask settles, snoozes, or closes).
pub(crate) fn clear_ephemeral_for_session(session_id: &str) {
    with_store(|store| {
        store.by_notification.retain(|_, entry| {
            if entry.session_id != session_id {
                return true;
            }
            entry.target.window_id.is_some() && entry.todo_tag.is_some()
        });
        if store
            .pending_by_session
            .get(session_id)
            .is_some_and(|(tag, target)| target.window_id.is_none() || tag.is_none())
        {
            store.pending_by_session.remove(session_id);
        }
        let latest_valid = store
            .latest_by_session
            .get(session_id)
            .is_some_and(|id| store.by_notification.contains_key(id));
        if !latest_valid {
            let newest = store
                .by_notification
                .iter()
                .filter(|(_, entry)| entry.session_id == session_id)
                .max_by_key(|(_, entry)| entry.recorded_at_ms)
                .map(|(id, _)| id.clone());
            match newest {
                Some(id) => {
                    store.latest_by_session.insert(session_id.to_string(), id);
                }
                None => {
                    store.latest_by_session.remove(session_id);
                }
            }
        }
    });
}

/// Fast-path O(1) check used by `write_work_item` / `delete_work_item` to skip SQL reads when
/// a session currently holds no window target in memory.
pub(crate) fn has_window_target_for_session(session_id: &str) -> bool {
    with_store(|store| {
        store.pending_by_session.contains_key(session_id)
            || store
                .by_notification
                .values()
                .any(|entry| entry.session_id == session_id && entry.target.window_id.is_some())
    })
}

fn pending_for_session(session_id: &str) -> Option<(Option<String>, ScreenTarget)> {
    with_store(|store| store.pending_by_session.get(session_id).cloned())
}

fn entry_matches_active(entry: &StoredTarget, active: &[(Option<String>, ScreenTarget)]) -> bool {
    let Some(wid) = entry.target.window_id else {
        return true;
    };
    active.iter().any(|(tag, target)| {
        if target.window_id != Some(wid) {
            return false;
        }
        match (entry.todo_tag.as_deref(), tag.as_deref()) {
            (Some(entry_tag), Some(active_tag)) => entry_tag.eq_ignore_ascii_case(active_tag),
            (Some(_), None) => false,
            (None, _) => true,
        }
    })
}

/// Atomically reconciles `session_id`'s stored window targets against its live open, non-snoozed
/// to-dos and coordinator work asks (`active`), preserving sibling workers' open window ties
/// while dropping only targets whose owning to-do settled, was snoozed, or closed.
pub(crate) fn sync_session_targets(
    db: &rusqlite::Connection,
    session_id: &str,
    active: &[(Option<String>, ScreenTarget)],
    latest: Option<(Option<String>, ScreenTarget)>,
) -> SyncResult {
    let unread_id = super::store::latest_unread_notification_id(db, session_id)
        .ok()
        .flatten();
    let has_unread_notification = unread_id.is_some();

    let changed = with_store(|store| {
        let mut changed = false;

        // 1. Reconcile `pending_by_session` for future notifications.
        match &latest {
            Some(next_pending) => {
                if store.pending_by_session.get(session_id) != Some(next_pending) {
                    store
                        .pending_by_session
                        .insert(session_id.to_string(), next_pending.clone());
                    changed = true;
                }
            }
            None => {
                if store.pending_by_session.remove(session_id).is_some() {
                    changed = true;
                }
            }
        }

        // 2. Drop notification window entries for `session_id` whose owning to-do is no longer active.
        let before = store.by_notification.len();
        store.by_notification.retain(|_, entry| {
            if entry.session_id != session_id || entry.target.window_id.is_none() {
                return true;
            }
            entry_matches_active(entry, active)
        });
        if store.by_notification.len() != before {
            changed = true;
        }

        // 3. Attach `latest` to the newest unread notification row if one exists and does not
        //    already belong to a different still-active to-do.
        if let (Some(nid), Some((tag, target))) = (unread_id.as_deref(), &latest) {
            let existing = store.by_notification.get(nid);
            let belongs_to_other_active_todo = existing.is_some_and(|entry| {
                entry.session_id == session_id
                    && entry.target.window_id.is_some()
                    && entry_matches_active(entry, active)
                    && match (entry.todo_tag.as_deref(), tag.as_deref()) {
                        (Some(a), Some(b)) => !a.eq_ignore_ascii_case(b),
                        _ => false,
                    }
            });
            if !belongs_to_other_active_todo {
                let already_same = existing.is_some_and(|entry| {
                    entry.session_id == session_id
                        && entry.todo_tag == *tag
                        && entry.target == *target
                });
                if !already_same {
                    store.by_notification.insert(
                        nid.to_string(),
                        StoredTarget {
                            session_id: session_id.to_string(),
                            todo_tag: tag.clone(),
                            recorded_at_ms: now_ms(),
                            target: target.clone(),
                        },
                    );
                    store
                        .latest_by_session
                        .insert(session_id.to_string(), nid.to_string());
                    prune_store(store);
                    changed = true;
                }
            }
        }

        // 4. Keep `latest_by_session` pointing at a surviving notification row (newest by time),
        //    or remove it when none remain.
        let latest_valid = store
            .latest_by_session
            .get(session_id)
            .is_some_and(|id| store.by_notification.contains_key(id));
        if !latest_valid {
            let newest = store
                .by_notification
                .iter()
                .filter(|(_, entry)| entry.session_id == session_id)
                .max_by_key(|(_, entry)| entry.recorded_at_ms)
                .map(|(id, _)| id.clone());
            match newest {
                Some(id) => {
                    store.latest_by_session.insert(session_id.to_string(), id);
                }
                None => {
                    store.latest_by_session.remove(session_id);
                }
            }
        }

        changed
    });

    SyncResult {
        changed,
        has_unread_notification,
    }
}

/// Active window-pinned targets `(session_id, window_id, pid, bundle_id)` for live-window pruning.
/// Returns an empty vec with zero work when no waiting-window to-do is active.
pub(crate) fn active_window_targets() -> Vec<(String, u32, Option<u32>, Option<String>)> {
    with_store(|store| {
        let mut out = Vec::new();
        for entry in store.by_notification.values() {
            if let Some(wid) = entry.target.window_id {
                if !out
                    .iter()
                    .any(|(sid, id, _, _)| sid == &entry.session_id && *id == wid)
                {
                    out.push((
                        entry.session_id.clone(),
                        wid,
                        entry.target.pid,
                        entry.target.bundle_id.clone(),
                    ));
                }
            }
        }
        for (session_id, (_, target)) in &store.pending_by_session {
            if let Some(wid) = target.window_id {
                if !out
                    .iter()
                    .any(|(sid, id, _, _)| sid == session_id && *id == wid)
                {
                    out.push((
                        session_id.clone(),
                        wid,
                        target.pid,
                        target.bundle_id.clone(),
                    ));
                }
            }
        }
        out
    })
}

/// Drops every stored target pointing at `window_id` (called when that window closes or becomes
/// protected). Returns the affected session ids.
pub(crate) fn drop_window_target(window_id: u32) -> Vec<String> {
    with_store(|store| {
        let mut sessions = Vec::new();
        store.by_notification.retain(|_, entry| {
            if entry.target.window_id == Some(window_id) {
                if !sessions.contains(&entry.session_id) {
                    sessions.push(entry.session_id.clone());
                }
                false
            } else {
                true
            }
        });
        for sid in &sessions {
            let still_valid = store
                .latest_by_session
                .get(sid)
                .is_some_and(|id| store.by_notification.contains_key(id));
            if !still_valid {
                let newest = store
                    .by_notification
                    .iter()
                    .filter(|(_, entry)| entry.session_id == *sid)
                    .max_by_key(|(_, entry)| entry.recorded_at_ms)
                    .map(|(id, _)| id.clone());
                match newest {
                    Some(id) => {
                        store.latest_by_session.insert(sid.clone(), id);
                    }
                    None => {
                        store.latest_by_session.remove(sid);
                    }
                }
            }
        }
        store.pending_by_session.retain(|session_id, (_, target)| {
            if target.window_id == Some(window_id) {
                if !sessions.contains(session_id) {
                    sessions.push(session_id.clone());
                }
                false
            } else {
                true
            }
        });
        sessions
    })
}

pub(crate) fn target_for_notification(notification_id: &str) -> Option<ScreenTarget> {
    with_store(|store| {
        store
            .by_notification
            .get(notification_id)
            .map(|entry| entry.target.clone())
    })
}

pub(crate) fn target_for_session(session_id: &str) -> Option<ScreenTarget> {
    with_store(|store| {
        let notif_id = store.latest_by_session.get(session_id)?;
        store
            .by_notification
            .get(notif_id)
            .map(|entry| entry.target.clone())
    })
}

pub(crate) fn push_target_for_notification(notification_id: &str) -> Option<PushScreenTarget> {
    target_for_notification(notification_id).map(|target| target.to_push_target())
}

/// Attaches additive `screenTarget` JSON to matching notification feed rows.
pub(crate) fn overlay_feed_items(items: &mut [Value]) {
    with_store(|store| {
        if store.by_notification.is_empty() {
            return;
        }
        for item in items.iter_mut() {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some(entry) = store.by_notification.get(id) {
                if let Ok(value) = serde_json::to_value(&entry.target) {
                    item["screenTarget"] = value;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_target_parses_and_sanitizes_fields() {
        let parsed = parse_explicit_target(&json!({
            "windowId": 42,
            "displayId": 1,
            "appName": "  macOS\nInstaller\t",
            "bundleId": "com.apple.installer",
            "pid": 9001,
            "reason": "waitingWindow"
        }))
        .expect("target");
        assert_eq!(parsed.window_id, Some(42));
        assert_eq!(parsed.display_id, Some(1));
        assert_eq!(parsed.app_name.as_deref(), Some("macOS Installer"));
        assert_eq!(parsed.bundle_id.as_deref(), Some("com.apple.installer"));
        assert_eq!(parsed.pid, Some(9001));
        assert!(parsed.verified);
    }

    #[test]
    fn protected_bundle_strips_window_id_and_unverifies() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let session = json!({
            "projectId": "p1",
            "sessionId": "s-protected-test",
            "lifecycleState": "running",
        });
        let row = json!({
            "id": "notif-protected-test",
            "sessionId": "s-protected-test",
            "kind": "needsInput",
        });
        let mut params = Map::new();
        params.insert(
            "screenTarget".into(),
            json!({
                "windowId": 77,
                "bundleId": "com.apple.SecurityAgent",
                "appName": "SecurityAgent",
                "reason": "waitingWindow"
            }),
        );
        let recorded =
            record_from_attention(&paths, &session, &row, &Map::new(), &params).expect("recorded");
        assert_eq!(recorded.window_id, None);
        assert!(!recorded.verified);
        clear_for_session("s-protected-test");
    }

    #[test]
    fn overlay_and_clear_lifecycle() {
        let target = ScreenTarget {
            reason: REASON_WAITING_WINDOW.into(),
            window_id: Some(1234),
            display_id: Some(1),
            app_name: Some("Finder".into()),
            bundle_id: Some("com.apple.finder".into()),
            pid: Some(500),
            verified: true,
            mode: Some("windowOnly".into()),
            has_typed_approval: false,
        };
        record_target("notif-overlay-1", "sess-overlay-1", target.clone());
        let mut items = vec![
            json!({ "id": "notif-overlay-1", "sessionId": "sess-overlay-1" }),
            json!({ "id": "notif-other", "sessionId": "sess-other" }),
        ];
        overlay_feed_items(&mut items);
        assert_eq!(items[0]["screenTarget"]["windowId"], json!(1234));
        assert_eq!(items[0]["screenTarget"]["mode"], json!("windowOnly"));
        assert!(items[1].get("screenTarget").is_none());

        let push = push_target_for_notification("notif-overlay-1").expect("push target");
        assert_eq!(push.window_id, Some(1234));
        assert_eq!(push.app_name.as_deref(), Some("Finder"));

        clear_for_session("sess-overlay-1");
        assert!(target_for_notification("notif-overlay-1").is_none());
        assert!(target_for_session("sess-overlay-1").is_none());
    }

    #[test]
    fn needs_you_window_target_attaches_drops_on_close_and_keeps_ghostex_approval_in_chat() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            r#"{"remoteScreenEnabled":true}"#,
        )
        .unwrap();
        let session = json!({
            "projectId": "p1",
            "sessionId": "s-todo-win-1",
            "lifecycleState": "running",
            "runtimeSettings": {
                "sessionNeedsYou": {
                    "last": 1,
                    "open": [{
                        "tag": "Q1",
                        "title": "Click Allow in Safari",
                        "askedAt": "2026-12-21T19:00:00Z",
                        "screenTarget": {
                            "reason": "waitingWindow",
                            "windowId": 4242,
                            "displayId": 1,
                            "appName": "Safari",
                            "bundleId": "com.apple.Safari",
                            "pid": 888,
                            "verified": true,
                            "mode": "windowOnly"
                        }
                    }]
                }
            }
        });
        let row = json!({
            "id": "notif-todo-win-1",
            "sessionId": "s-todo-win-1",
            "kind": "needsInput",
        });

        let recorded = record_from_attention(&paths, &session, &row, &Map::new(), &Map::new())
            .expect("waiting window target recorded from open to-do");
        assert_eq!(recorded.reason, REASON_WAITING_WINDOW);
        assert_eq!(recorded.window_id, Some(4242));
        assert_eq!(recorded.mode.as_deref(), Some("windowOnly"));
        assert!(recorded.verified);
        assert_eq!(
            push_target_for_notification("notif-todo-win-1").and_then(|p| p.window_id),
            Some(4242)
        );
        assert!(active_window_targets()
            .iter()
            .any(|(sid, wid, _, _)| sid == "s-todo-win-1" && *wid == 4242));

        // Dropping when window closes clears both feed overlay and push target.
        let affected = drop_window_target(4242);
        assert_eq!(affected, vec!["s-todo-win-1".to_string()]);
        assert!(target_for_notification("notif-todo-win-1").is_none());

        // An active approval inside Ghostex keeps window_id = None so tapping opens the chat.
        let prompt = json!({
            "kind": "approval",
            "tool": "Bash",
            "summary": "npm test",
            "toolUseId": "toolu_in_chat_1",
            "reason": "Run test suite",
        })
        .to_string();
        let mut approval_session = session.clone();
        approval_session["runtimeSettings"]["agentActivity"] = json!({
            "activity": "attention",
            "sessionChatPrompt": prompt,
        });
        let approval_row = json!({
            "id": "notif-approval-in-chat",
            "sessionId": "s-todo-win-1",
            "kind": "needsInput",
        });
        let approval_target = record_from_attention(
            &paths,
            &approval_session,
            &approval_row,
            &Map::new(),
            &Map::new(),
        )
        .expect("approval target");
        assert_eq!(approval_target.reason, REASON_APPROVAL);
        assert_eq!(approval_target.window_id, None);
        assert!(approval_target.has_typed_approval);
        clear_for_session("s-todo-win-1");
    }
}
