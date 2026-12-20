use serde_json::Value;

/// Copies arrive in display order, so a tie keeps the preferred computer.
pub(crate) fn newest_reading<'a>(copies: &[&'a Value]) -> Option<&'a Value> {
    copies
        .iter()
        .enumerate()
        .max_by_key(|(at, copy)| (readable(copy), read_at(copy), std::cmp::Reverse(*at)))
        .map(|(_, copy)| *copy)
}

// Same rule as gx-chat-core menus/limits_cards.rs limit_bar. The sidebar
// checks on every draw, so avoid formatting whole cards just to test it.
pub(super) fn readable(copy: &Value) -> bool {
    copy["usage"].as_array().is_some_and(|windows| {
        windows
            .iter()
            .any(|w| w["usedPercent"].as_f64().is_some_and(f64::is_finite))
    })
}

/// When the copy's computer last read its limits (epoch ms), oldest when it does not say.
fn read_at(copy: &Value) -> i64 {
    match &copy["usageUpdatedAt"] {
        Value::String(at) => chrono::DateTime::parse_from_rfc3339(at)
            .map(|at| at.timestamp_millis())
            .unwrap_or(i64::MIN),
        Value::Number(at) => at.as_f64().map_or(i64::MIN, |at| at as i64),
        _ => i64::MIN,
    }
}

// CDXC:AgentProviders 2026-12-20 DECISION: Q2054 automatic readings, Claude Swap
// first. A synced name without a local login must not mask another computer's
// limits. Only the reading follows the source. Sign-in, resets and history stay put.
pub(super) fn meter_reading<'a>(shown: &'a Value, copies: &[&'a Value]) -> &'a Value {
    if copies.len() < 2 || shown["provider"] != "claude" || shown["hub"] == true {
        return shown;
    }
    newest_reading(copies)
        .filter(|row| readable(row))
        .unwrap_or(shown)
}
