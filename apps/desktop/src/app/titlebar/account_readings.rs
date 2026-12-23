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

// CDXC:AgentProviders 2026-12-23 DECISION: Q2054 automatic readings, for Claude and,
// since the calmer tiles (Q2389 A), Codex too: a Codex account with no login here showed
// an empty tile while another computer had its limits. A synced name without a local login
// must not mask another computer's limits. Only the reading follows the source. Sign-in,
// resets and history stay put. Supersedes the Claude-only rule of 2026-12-20.
pub(super) fn meter_reading<'a>(shown: &'a Value, copies: &[&'a Value]) -> &'a Value {
    if copies.len() < 2 || !borrows_readings(shown) {
        return shown;
    }
    newest_reading(copies)
        .filter(|row| readable(row))
        .unwrap_or(shown)
}

/// Whether an account's limits may come from another computer's copy of it.
pub(super) fn borrows_readings(account: &Value) -> bool {
    matches!(account["provider"].as_str(), Some("claude" | "codex")) && account["hub"] != true
}

/// CDXC:AgentProviders 2026-12-10 DECISION:
/// User (issue #1523, supersedes the 2026-09-11 "two tightest of five-hour, weekly and Fable" rule, which silently swapped which limits a tile showed): a Claude account whose plan reports a five-hour limit ($20 and $100 plans) always shows its five-hour and weekly limits; one that reports none ($200 plan) shows its Fable weekly limit and its weekly limit. No setting. Same rule as `account_headline_windows` in packages/gx-chat-core/src/menus/accounts_data.rs and packages/gx-core/src/sidebar_accounts/usage.rs; the popup in apps/desktop/src/app/window/account_usage/limits.rs still lists every limit.
/// The popup draws these rows in order. The Claude chip takes the first two.
/// A missing label means the popup uses the window's own model and duration.
pub(crate) fn limit_rows(
    windows: &[Value],
    codex: bool,
) -> Vec<(Option<&Value>, Option<&'static str>)> {
    let main = || {
        windows
            .iter()
            .filter(|w| w["model"].is_null() && w["id"] != "spend")
    };
    let session = main().find(|w| w["id"] == "fiveHour" || w["limitWindowSeconds"] == 18000);
    let weekly = main()
        .find(|w| w["id"] == "sevenDay" || w["limitWindowSeconds"].as_i64().unwrap_or(0) >= 604800);
    let mut scoped = windows
        .iter()
        .filter(|w| w["model"].as_str().is_some_and(|s| !s.is_empty()));
    let model = if codex {
        None
    } else {
        scoped
            .clone()
            .find(|w| {
                w["model"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains("fable")
            })
            .or_else(|| scoped.next())
    };
    let mut rows = Vec::with_capacity(3);
    if session.is_some() || codex || (weekly.is_none() && model.is_none()) {
        rows.push((session, Some("5h limit")));
    } else if model.is_some() {
        rows.push((model, None));
    }
    rows.push((weekly, Some("7d limit")));
    if session.is_some() && model.is_some() {
        rows.push((model, None));
    }
    rows
}

// Claude Swap can keep a successful reading through a missed poll. Allow three
// normal five-minute polls before warning even when no error was reported.
pub(crate) fn overdue(account: &Value, now: i64) -> bool {
    if account["provider"] != "claude" {
        return false;
    }
    let stamp = read_at(account);
    stamp != i64::MIN && now.saturating_sub(stamp) >= 15 * 60_000
}
