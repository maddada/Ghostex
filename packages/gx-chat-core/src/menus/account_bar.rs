//! The account button before the model pill: the agent's logo with a thin bar under it that fills
//! with the account's tightest limit. It opens the Switch Account panel.
//!
//! SEE-ALSO: apps/desktop/src/app/native_chat/account_bar.rs,
//! apps/mobile/app/src/chat/native/composer/AccountBar.tsx.

use serde::Serialize;
use serde_json::Value;

use crate::menus::accounts_data::{
    is_five_hour_window, is_weekly_window, js_number_text, js_number_value, js_round, Account,
    AccountsState, UsageWindow,
};
use crate::menus::native_accounts::account_text;

const WARN_PERCENT: f64 = 80.0;
const FULL_PERCENT: f64 = 90.0;

/// How the bar is coloured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BarTone {
    #[default]
    Normal,
    Warn,
    Full,
}

/// `optionLabels.accountBar`, present for every chat of an agent Ghostex keeps accounts of. While
/// it is, the logo has the button's room, so nothing in the row moves when the accounts and their
/// usage arrive later than the chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountBar {
    /// The logo is a button that opens the Switch Account panel; otherwise it stays part of the
    /// model pill, in the same place.
    pub button: bool,
    /// The chat's account is known, so the bar is drawn, empty while it has no reading.
    pub known: bool,
    /// 0 to 100 used of the limit that runs out first, absent while the account has no reading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<Value>,
    pub tone: BarTone,
    /// The tooltip's first line: "Switch account", or "Accounts" with no other account to switch to.
    pub title: &'static str,
    /// "Work: 95% of the weekly limit used", the account's name alone without a reading, empty
    /// while the account is not known.
    pub label: String,
}

/// The bar for the account this chat is on.
///
/// CDXC:AgentProviders 2026-12-30 DECISION:
/// User, of the circle round the logo (Q3959): "i dont like the circle around the logo but i want in the chatbox or pills indicator for usage remaining somehow". Of twelve looks they picked the thin bar under the logo (Q3988 B), showing the percent used (Q3989), always, with a single account too (Q3990). Supersedes the circle of the same day (Q3832), whose other rules stay: the logo is a button of its own, and the bar shows the weekly or the five-hour limit, whichever is closer to running out ("If my weekly is literally at 95%, show me the weekly circle instead of showing me the 5-hour one"), so the weekly one on a plan without a five-hour limit. "at 90%, we make it red. At 80%, we make it yellow". A model's own weekly limit (Fable) is not one of the two. More actions > Switch Account stays; this supersedes its being the only place (2026-09-06).
pub fn account_bar(
    accounts: Option<&AccountsState>,
    button: bool,
    hide_account_emails: bool,
    now_ms: i64,
) -> AccountBar {
    let mut bar = AccountBar {
        button,
        title: "Accounts",
        ..AccountBar::default()
    };
    let Some(accounts) = accounts.filter(|_| button) else {
        return bar;
    };
    let session = accounts.session.as_ref();
    let Some(active) = accounts.account(session.and_then(|session| session.account_id.as_deref()))
    else {
        return bar;
    };
    let can_switch = accounts.accounts.iter().any(|account| {
        account.registered
            && !account.user_disabled
            && !account.refuses_chat
            && account.provider == active.provider
            && account.id != active.id
    });
    if can_switch {
        bar.title = "Switch account";
    }
    bar.known = true;
    bar.label = account_text(hide_account_emails, account_name(active));
    if let Some((used, limit)) = tightest_limit(active, now_ms) {
        // The colour follows the number the label shows, so "90%" is never still yellow.
        let shown = js_round(used);
        bar.percent = Some(js_number_value(shown.clamp(0.0, 100.0)));
        bar.tone = if shown >= FULL_PERCENT {
            BarTone::Full
        } else if shown >= WARN_PERCENT {
            BarTone::Warn
        } else {
            BarTone::Normal
        };
        bar.label = format!(
            "{}: {}% of the {limit} limit used",
            bar.label,
            js_number_text(shown)
        );
    }
    bar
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

    fn bar_of(usage: Value) -> AccountBar {
        bar(
            usage,
            json!({"id": "b", "provider": "claude", "name": "Home", "registered": true}),
        )
    }

    fn bar(usage: Value, other: Value) -> AccountBar {
        let state = AccountsState::from_value(&json!({
            "accounts": [
                {"id": "a", "provider": "claude", "name": "Work", "registered": true, "status": "ready", "usage": usage},
                other,
            ],
            "session": {"provider": "claude", "accountId": "a"},
        }));
        account_bar(Some(&state), true, false, 1_000_000)
    }

    fn weekly(used: f64) -> Value {
        json!({"id": "sevenDay", "usedPercent": used, "limitWindowSeconds": 604_800})
    }

    fn five_hour(used: f64) -> Value {
        json!({"id": "fiveHour", "usedPercent": used, "limitWindowSeconds": 18_000})
    }

    #[test]
    fn the_limit_closer_to_running_out_is_shown() {
        let label = |usage| bar_of(usage).label;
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
            bar_of(json!([fable, weekly(31.0)])).percent,
            Some(json!(31))
        );
    }

    #[test]
    fn yellow_from_80_and_red_from_90() {
        for (used, tone) in [
            (79.4, BarTone::Normal),
            (79.5, BarTone::Warn),
            (80.0, BarTone::Warn),
            (89.0, BarTone::Warn),
            (90.0, BarTone::Full),
            (140.0, BarTone::Full),
        ] {
            assert_eq!(bar_of(json!([weekly(used)])).tone, tone, "{used}");
        }
        assert_eq!(bar_of(json!([weekly(140.0)])).percent, Some(json!(100)));
    }

    #[test]
    fn a_window_that_has_reset_counts_as_empty() {
        let mut over = five_hour(97.0);
        over["resetsAt"] = json!("1970-01-01T00:00:01Z");
        assert_eq!(
            bar_of(json!([over, weekly(12.0)])).label,
            "Work: 12% of the weekly limit used"
        );
    }

    #[test]
    fn an_account_without_a_reading_keeps_an_empty_bar() {
        let empty = bar_of(json!([]));
        assert_eq!(
            (empty.known, empty.percent, empty.label.as_str()),
            (true, None, "Work")
        );
    }

    /// "always", also with one account (Q3990).
    #[test]
    fn a_single_account_keeps_its_bar() {
        for other in [
            json!({"id": "b", "provider": "codex", "name": "Home", "registered": true}),
            json!({"id": "b", "provider": "claude", "name": "Home", "registered": true, "userDisabled": true}),
            json!({"id": "b", "provider": "claude", "name": "Home", "registered": false}),
            json!({"id": "b", "provider": "claude", "name": "Home", "registered": true, "switchRefusal": "apart"}),
        ] {
            let alone = bar(json!([weekly(50.0)]), other);
            assert_eq!((alone.percent, alone.title), (Some(json!(50)), "Accounts"));
        }
        assert_eq!(bar_of(json!([weekly(50.0)])).title, "Switch account");
    }

    /// The logo has its room before the accounts are read, so their arrival moves nothing.
    #[test]
    fn the_room_is_there_before_the_accounts_are() {
        let early = account_bar(None, true, false, 0);
        assert!(early.button && !early.known && early.percent.is_none() && early.label.is_empty());
        assert!(!account_bar(None, false, false, 0).button);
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
        let label = account_bar(Some(&state), true, true, 0).label;
        assert!(!label.contains("someone@example.com"), "{label}");
    }
}
