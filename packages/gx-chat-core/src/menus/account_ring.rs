//! The account button before the model pill: the agent's logo in a circle that fills with the
//! account's tightest limit, and opens the Switch Account panel.
//!
//! SEE-ALSO: apps/desktop/src/app/native_chat/account_ring.rs,
//! apps/mobile/app/src/chat/native/composer/AccountRing.tsx.

use serde::Serialize;
use serde_json::Value;

use crate::menus::accounts_data::{
    is_five_hour_window, is_weekly_window, js_number_text, js_number_value, js_round, Account,
    AccountsState, UsageWindow,
};
use crate::menus::native_accounts::account_text;

const WARN_PERCENT: f64 = 80.0;
const FULL_PERCENT: f64 = 90.0;

/// How the circle is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RingTone {
    Normal,
    Warn,
    Full,
}

/// `optionLabels.accountRing`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRing {
    /// 0 to 100 of the limit that runs out first, absent while the account has no reading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<Value>,
    pub tone: RingTone,
    /// "Work: 95% of the weekly limit used", the account's name alone without a reading.
    pub label: String,
}

/// The circle for the account this chat is on, or `None` when there is nothing to switch: no bound
/// account, or no other account of its agent that is turned on.
///
/// CDXC:AgentProviders 2026-12-30 DECISION:
/// User (Q3832 "The logo is the button"): "Put a circle around the logo, and make it so that when I hover it, it shows that it's clickable separately." The circle shows the weekly or the five-hour limit, whichever is closer to running out ("If my weekly is literally at 95%, show me the weekly circle instead of showing me the 5-hour one"), so the weekly one on a plan without a five-hour limit. "at 90%, we make it red. At 80%, we make it yellow". A model's own weekly limit (Fable) is not one of the two. More actions > Switch Account stays; this supersedes its being the only place (2026-09-06).
pub fn account_ring(
    accounts: Option<&AccountsState>,
    hide_account_emails: bool,
    now_ms: i64,
) -> Option<AccountRing> {
    let accounts = accounts?;
    let session = accounts.session.as_ref()?;
    let active = accounts.account(session.account_id.as_deref())?;
    let can_switch = accounts.accounts.iter().any(|account| {
        account.registered
            && !account.user_disabled
            && !account.refuses_chat
            && account.provider == active.provider
            && account.id != active.id
    });
    if !can_switch {
        return None;
    }
    let name = account_text(hide_account_emails, account_name(active));
    let Some((used, limit)) = tightest_limit(active, now_ms) else {
        return Some(AccountRing {
            percent: None,
            tone: RingTone::Normal,
            label: name,
        });
    };
    // The colour follows the number the label shows, so "90%" is never still yellow.
    let shown = js_round(used);
    Some(AccountRing {
        percent: Some(js_number_value(shown.clamp(0.0, 100.0))),
        tone: if shown >= FULL_PERCENT {
            RingTone::Full
        } else if shown >= WARN_PERCENT {
            RingTone::Warn
        } else {
            RingTone::Normal
        },
        label: format!(
            "{name}: {}% of the {limit} limit used",
            js_number_text(shown)
        ),
    })
}

fn account_name(account: &Account) -> &str {
    [
        Some(account.name.as_str()),
        account.email.as_deref(),
        account.indicator.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|name| !name.is_empty() && *name != "-")
    .unwrap_or("This account")
}

/// The used percentage and the name of the account's weekly or five-hour limit, whichever is
/// closer to running out; the weekly one when both are equal.
fn tightest_limit(account: &Account, now_ms: i64) -> Option<(f64, &'static str)> {
    let used = |is_kind: fn(&UsageWindow) -> bool| {
        account
            .usage
            .iter()
            .filter(|window| window.scoped_model().is_none())
            .find(|window| is_kind(window))
            .and_then(|window| used_now(window, now_ms))
    };
    let weekly = used(is_weekly_window).map(|used| (used, "weekly"));
    let five_hour = used(is_five_hour_window).map(|used| (used, "5-hour"));
    match (weekly, five_hour) {
        (Some(weekly), Some(five_hour)) if five_hour.0 > weekly.0 => Some(five_hour),
        (Some(weekly), _) => Some(weekly),
        (None, five_hour) => five_hour,
    }
}

/// A reading whose reset time has passed describes a window that is over, so it counts as empty.
fn used_now(window: &UsageWindow, now_ms: i64) -> Option<f64> {
    let used = window.used_percent.filter(|used| used.is_finite())?;
    let over = window
        .resets_at
        .as_deref()
        .and_then(crate::menus::time::parse_iso_millis)
        .is_some_and(|at| at <= now_ms);
    Some(if over { 0.0 } else { used })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ring_of(usage: Value) -> Option<AccountRing> {
        ring(
            usage,
            json!({"id": "b", "provider": "claude", "name": "Home", "registered": true}),
        )
    }

    fn ring(usage: Value, other: Value) -> Option<AccountRing> {
        let state = AccountsState::from_value(&json!({
            "accounts": [
                {"id": "a", "provider": "claude", "name": "Work", "registered": true, "status": "ready", "usage": usage},
                other,
            ],
            "session": {"provider": "claude", "accountId": "a"},
        }));
        account_ring(Some(&state), false, 1_000_000)
    }

    fn weekly(used: f64) -> Value {
        json!({"id": "sevenDay", "usedPercent": used, "limitWindowSeconds": 604_800})
    }

    fn five_hour(used: f64) -> Value {
        json!({"id": "fiveHour", "usedPercent": used, "limitWindowSeconds": 18_000})
    }

    #[test]
    fn the_limit_closer_to_running_out_is_shown() {
        let label = |usage| ring_of(usage).unwrap().label;
        assert_eq!(
            label(json!([five_hour(20.0), weekly(95.0)])),
            "Work: 95% of the weekly limit used"
        );
        assert_eq!(
            label(json!([five_hour(60.0), weekly(40.0)])),
            "Work: 60% of the 5-hour limit used"
        );
        assert_eq!(
            label(json!([five_hour(40.0), weekly(40.0)])),
            "Work: 40% of the weekly limit used"
        );
    }

    /// The $200 plan reports a weekly and a Fable limit, and no five-hour one.
    #[test]
    fn a_plan_without_a_five_hour_limit_shows_its_weekly_one() {
        let fable = json!({"id": "fable", "model": "Fable", "usedPercent": 99, "limitWindowSeconds": 604_800});
        assert_eq!(
            ring_of(json!([fable, weekly(31.0)])).unwrap().percent,
            Some(json!(31))
        );
    }

    #[test]
    fn yellow_from_80_and_red_from_90() {
        for (used, tone) in [
            (79.4, RingTone::Normal),
            (79.5, RingTone::Warn),
            (80.0, RingTone::Warn),
            (89.0, RingTone::Warn),
            (90.0, RingTone::Full),
            (140.0, RingTone::Full),
        ] {
            assert_eq!(ring_of(json!([weekly(used)])).unwrap().tone, tone, "{used}");
        }
        assert_eq!(
            ring_of(json!([weekly(140.0)])).unwrap().percent,
            Some(json!(100))
        );
    }

    #[test]
    fn a_window_that_has_reset_counts_as_empty() {
        let mut over = five_hour(97.0);
        over["resetsAt"] = json!("1970-01-01T00:00:01Z");
        assert_eq!(
            ring_of(json!([over, weekly(12.0)])).unwrap().label,
            "Work: 12% of the weekly limit used"
        );
    }

    #[test]
    fn an_account_without_a_reading_keeps_an_empty_circle() {
        let empty = ring_of(json!([])).unwrap();
        assert_eq!((empty.percent, empty.label.as_str()), (None, "Work"));
    }

    #[test]
    fn nothing_to_switch_to_means_no_circle() {
        for other in [
            json!({"id": "b", "provider": "codex", "name": "Home", "registered": true}),
            json!({"id": "b", "provider": "claude", "name": "Home", "registered": true, "userDisabled": true}),
            json!({"id": "b", "provider": "claude", "name": "Home", "registered": false}),
            json!({"id": "b", "provider": "claude", "name": "Home", "registered": true, "switchRefusal": "apart"}),
        ] {
            assert_eq!(ring(json!([weekly(50.0)]), other), None);
        }
    }

    #[test]
    fn hidden_emails_stay_hidden() {
        let state = AccountsState::from_value(&json!({
            "accounts": [
                {"id": "a", "provider": "claude", "name": "someone@example.com", "registered": true, "usage": [weekly(5.0)]},
                {"id": "b", "provider": "claude", "name": "Home", "registered": true},
            ],
            "session": {"provider": "claude", "accountId": "a"},
        }));
        let label = account_ring(Some(&state), true, 0).unwrap().label;
        assert!(!label.contains("someone@example.com"), "{label}");
    }
}
