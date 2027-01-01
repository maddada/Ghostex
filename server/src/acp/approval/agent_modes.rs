//! The agent's own modes that stand for Auto and for asking.

use super::*;

/// True when an ACP native mode id represents an automatic, edit-auto-approving, or bypass/yolo
/// mode that must not be chosen as the safe fallback when leaving `Auto`.
pub fn is_auto_or_bypass_mode_id(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    matches!(lower.as_str(), "auto" | "auto_mode" | "auto-mode")
        || lower.contains("bypass")
        || lower.contains("yolo")
        || lower.contains("full")
        || lower.contains("accept-all")
        || lower.contains("accept_all")
        || lower.contains("allow-all")
        || lower.contains("allow_all")
        || lower.contains("auto-approve")
        || lower.contains("auto_approve")
        || lower.contains("unrestricted")
        || lower.contains("accept-edit")
        || lower.contains("accept_edit")
        || lower.contains("auto-edit")
        || lower.contains("auto_edit")
        || lower.contains("dont_ask")
        || lower.contains("dont-ask")
}

/// Find the agent's advertised automatic ACP mode (e.g. `id: "auto"`), excluding edit-only or
/// bypass/yolo modes. Returns `None` when the agent advertises no automatic mode.
pub fn find_advertised_auto_mode_id(available_modes: &Value) -> Option<String> {
    let modes = available_modes.as_array()?;
    let mut fallback_label_match = None;
    for item in modes {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("modeId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let id_lower = id.to_ascii_lowercase();
        if matches!(id_lower.as_str(), "auto" | "auto_mode" | "auto-mode") {
            return Some(id.to_string());
        }
        let label_lower = item
            .get("name")
            .or_else(|| item.get("label"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if fallback_label_match.is_none()
            && label_lower == "auto"
            && !id_lower.contains("edit")
            && !id_lower.contains("bypass")
            && !id_lower.contains("yolo")
            && !id_lower.contains("full")
        {
            fallback_label_match = Some(id.to_string());
        }
    }
    fallback_label_match
}

/// Find the agent's default/ask ACP mode to use when leaving `Auto` (so `Ask`, `Auto-edits`, and
/// `Full access` keep the agent sending `session/request_permission` to `acp-host`).
pub fn find_advertised_default_mode_id(
    available_modes: &Value,
    initial_mode: Option<&str>,
) -> Option<String> {
    let mode_ids: Vec<String> = available_modes
        .as_array()
        .map(|modes| {
            modes
                .iter()
                .filter_map(|item| {
                    item.get("id")
                        .or_else(|| item.get("modeId"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();

    for wanted in [
        "default",
        "ask",
        "manual",
        "supervised",
        "ask-for-approval",
        "approval-required",
        "normal",
        "standard",
        "code",
    ] {
        if let Some(id) = mode_ids.iter().find(|id| id.eq_ignore_ascii_case(wanted)) {
            return Some(id.clone());
        }
    }

    if let Some(initial) = initial_mode
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| !is_auto_or_bypass_mode_id(s))
    {
        return Some(initial.to_string());
    }

    // Fallback: any advertised mode that is not auto/bypass/edit-auto/plan.
    mode_ids.into_iter().find(|id| {
        let lower = id.to_ascii_lowercase();
        !is_auto_or_bypass_mode_id(id)
            && lower != "plan"
            && lower != "read-only"
            && lower != "readonly"
    })
}
