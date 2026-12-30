use serde_json::Value;

/// Copies arrive in display order, so a tie keeps the preferred computer.
pub(crate) fn newest_reading<'a>(copies: &[&'a Value]) -> Option<&'a Value> {
    newest_reading_at(copies, chrono::Utc::now().timestamp_millis())
}

fn newest_reading_at<'a>(copies: &[&'a Value], now: i64) -> Option<&'a Value> {
    let any_active_full = copies
        .iter()
        .any(|copy| readable(copy) && active_full_limit(copy, now));
    copies
        .iter()
        .enumerate()
        .max_by_key(|(at, copy)| {
            let usable = readable(copy);
            // A one-year-token copy showing `< 100%` cannot override an active confirmed 100%
            // limit on another computer (only a newer direct sign-in reading can prove a reset
            // credit cleared a full window).
            let beats_full = !any_active_full
                || active_full_limit(copy, now)
                || (copy["longToken"].is_null() && fresh(copy));
            (
                usable,
                usable && beats_full,
                read_at(copy),
                fresh(copy),
                std::cmp::Reverse(*at),
            )
        })
        .map(|(_, copy)| *copy)
}

fn fresh(copy: &Value) -> bool {
    copy["usageStale"] != true && copy["machineUnreachable"] != true
}

// Same rule as gx-chat-core menus/limits_cards.rs limit_bar. The sidebar
// checks on every draw, so avoid formatting whole cards just to test it.
// Exclude copies whose slot identity changed or that are disabled so they never
// lend a mismatched or paused reading to another computer's view.
pub(super) fn readable(copy: &Value) -> bool {
    if matches!(
        copy["status"].as_str(),
        Some("identityChanged" | "disabled")
    ) {
        return false;
    }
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
// An account-wide window confirmed at 100% with a future reset stays full until that reset,
// matching `server/src/accounts/long_token/usage.rs::apply`, so it is not marked overdue/old.
pub(crate) fn overdue(account: &Value, now: i64) -> bool {
    if account["provider"] != "claude" {
        return false;
    }
    if active_full_limit(account, now) {
        return false;
    }
    let stamp = read_at(account);
    stamp != i64::MIN && now.saturating_sub(stamp) >= 15 * 60_000
}

fn active_full_limit(account: &Value, now: i64) -> bool {
    account["usage"].as_array().is_some_and(|windows| {
        windows.iter().any(|w| {
            matches!(w["id"].as_str(), Some("fiveHour" | "sevenDay"))
                && w["usedPercent"].as_f64().is_some_and(|p| p >= 100.0)
                && w["resetsAt"]
                    .as_str()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .is_some_and(|at| at.timestamp_millis() > now)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn newest_reading_picks_newer_computer_and_skips_identity_changed_or_disabled() {
        let older = json!({
            "provider": "claude",
            "status": "ready",
            "usageUpdatedAt": "2026-05-01T15:00:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 85.0}],
            "titlebarMachine": "computer-a",
        });
        let newer = json!({
            "provider": "claude",
            "status": "ready",
            "usageUpdatedAt": "2026-05-01T15:10:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 100.0}],
            "titlebarMachine": "computer-b",
        });
        let mismatched = json!({
            "provider": "claude",
            "status": "identityChanged",
            "usageUpdatedAt": "2026-05-01T15:20:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 5.0}],
            "titlebarMachine": "other",
        });
        let disabled = json!({
            "provider": "claude",
            "status": "disabled",
            "usageUpdatedAt": "2026-05-01T15:25:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 2.0}],
            "titlebarMachine": "paused",
        });
        assert_eq!(
            newest_reading(&[&older, &newer, &mismatched, &disabled]).unwrap()["titlebarMachine"],
            json!("computer-b")
        );
        assert!(!readable(&mismatched));
        assert!(!readable(&disabled));
    }

    #[test]
    fn newest_reading_breaks_equal_timestamp_ties_toward_fresh_reachable_copy() {
        let stale = json!({
            "provider": "claude",
            "status": "ready",
            "usageStale": true,
            "usageUpdatedAt": "2026-05-01T15:10:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 40.0}],
            "titlebarMachine": "local",
        });
        let fresh = json!({
            "provider": "claude",
            "status": "ready",
            "usageStale": false,
            "usageUpdatedAt": "2026-05-01T15:10:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 40.0}],
            "titlebarMachine": "computer-a",
        });
        assert_eq!(
            newest_reading(&[&stale, &fresh]).unwrap()["titlebarMachine"],
            json!("computer-a")
        );
    }

    #[test]
    fn active_full_limit_is_not_marked_overdue() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-05-01T16:00:00Z")
            .unwrap()
            .timestamp_millis();
        let full = json!({
            "provider": "claude",
            "usageUpdatedAt": "2026-05-01T15:00:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 100.0, "resetsAt": "2026-05-06T08:00:00Z"}],
        });
        let partial = json!({
            "provider": "claude",
            "usageUpdatedAt": "2026-05-01T15:00:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 12.0, "resetsAt": "2026-05-06T08:00:00Z"}],
        });
        assert!(!overdue(&full, now));
        assert!(overdue(&partial, now));
    }

    #[test]
    fn active_full_limit_beats_newer_non_full_long_token_copy_but_yields_to_newer_direct_signin() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-05-01T16:00:00Z")
            .unwrap()
            .timestamp_millis();
        let direct_full = json!({
            "provider": "claude",
            "status": "ready",
            "longToken": null,
            "usageStale": false,
            "usageUpdatedAt": "2026-05-01T15:40:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 100.0, "resetsAt": "2026-05-06T08:00:00Z"}],
            "titlebarMachine": "direct-pc",
        });
        let token_low = json!({
            "provider": "claude",
            "status": "ready",
            "longToken": {"endsAt": "2027-05-01T00:00:00Z"},
            "usageStale": false,
            "usageUpdatedAt": "2026-05-01T15:45:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 22.0, "resetsAt": "2026-05-07T08:00:00Z"}],
            "titlebarMachine": "token-pc",
        });
        assert_eq!(
            newest_reading_at(&[&direct_full, &token_low], now).unwrap()["titlebarMachine"],
            json!("direct-pc")
        );

        let direct_reset = json!({
            "provider": "claude",
            "status": "ready",
            "longToken": null,
            "usageStale": false,
            "usageUpdatedAt": "2026-05-01T15:50:00Z",
            "usage": [{"id": "sevenDay", "usedPercent": 2.0, "resetsAt": "2026-05-06T08:00:00Z"}],
            "titlebarMachine": "direct-reset-pc",
        });
        assert_eq!(
            newest_reading_at(&[&direct_full, &direct_reset], now).unwrap()["titlebarMachine"],
            json!("direct-reset-pc")
        );
    }
}
