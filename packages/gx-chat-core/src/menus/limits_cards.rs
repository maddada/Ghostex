//! The Limits view's cards (the computer's Usage > Limits and the phone's Limits tab): each
//! account's limits as what is left, its closest limit first, the cards closest first.
//!
//! CDXC:AgentProviders 2026-12-04 DECISION:
//! User, on the Limits redesign page: Q442 "B, Cards, closest first": one card per account,
//! sorted by how close it is to a limit, its closest limit as the big number and the others small
//! below it. Q443: show what is LEFT, in both the words and the bar (the bar empties as you
//! spend). Q444: grey bars, turning warm at 15% or less left. Q446: the phone's Limits tab gets the
//! same design, so the order, the names and the maths live here for both.
//! SEE-ALSO: apps/desktop/src/app/window/usage_window/render.rs (the computer's cards),
//! apps/mobile/app/src/usage/ (the phone's cards, through gx-chat-wasm's `limitsCards`).

use serde::Serialize;
use serde_json::Value;

use crate::jsnum::{js_number as js_number_text, js_round};
use crate::menus::accounts_data::{format_reset_countdown, Account, UsageWindow};

/// A limit at or under this many percent left is drawn warm.
pub const LOW_LEFT_PERCENT: f64 = 15.0;

/// One limit on a card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitBar {
    /// "5 hours", "Week", "Month", "Opus week", "Claude/GPT 5 hours".
    pub name: String,
    /// What is left, 0 to 100, rounded: the bar's length.
    pub left: f64,
    /// "3%".
    pub value: String,
    /// At or under `LOW_LEFT_PERCENT` left.
    pub low: bool,
    /// The bare countdown ("2h 36m"), "due" under a minute, absent without a reset time.
    pub reset_in: Option<String>,
}

/// One account's card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsCard {
    /// The account's position in the rows given.
    pub index: usize,
    /// The limit with the least left (the big number); absent when no limit could be read.
    pub closest: Option<LimitBar>,
    /// The account's other limits, in the order the computer lists them.
    pub others: Vec<LimitBar>,
    /// No limit could be read and Try again (`readUsageNow`) can read this account (Q445).
    pub try_again: bool,
}

/// The cards for `rows` (each an account with its `usage` windows): accounts with readable limits
/// first, closest to a limit first (ties keep the rows' order), then the ones without.
pub fn limits_cards(rows: &[Value], now_ms: i64) -> Vec<LimitsCard> {
    let mut cards: Vec<LimitsCard> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let account = Account::from_value(row);
            let mut bars: Vec<LimitBar> = account
                .usage
                .iter()
                .filter_map(|window| limit_bar(window, now_ms))
                .collect();
            let closest = bars
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.left.total_cmp(&b.1.left).then(a.0.cmp(&b.0)))
                .map(|(at, _)| at)
                .map(|at| bars.remove(at));
            LimitsCard {
                index,
                try_again: closest.is_none() && can_read_again(row, &account),
                closest,
                others: bars,
            }
        })
        .collect();
    cards.sort_by(|a, b| match (&a.closest, &b.closest) {
        (Some(a), Some(b)) => a.left.total_cmp(&b.left),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    cards
}

fn limit_bar(window: &UsageWindow, now_ms: i64) -> Option<LimitBar> {
    let used = window.used_percent.filter(|used| used.is_finite())?;
    let left = js_round(100.0 - used.clamp(0.0, 100.0));
    Some(LimitBar {
        name: limit_name(window),
        left,
        value: format!("{}%", js_number_text(left)),
        low: left <= LOW_LEFT_PERCENT,
        reset_in: window
            .resets_at
            .as_deref()
            .and_then(crate::menus::time::parse_iso_millis)
            .map(|at| at - now_ms)
            .map(|remaining| {
                // Under a minute the countdown would floor to "0m".
                if remaining >= 60_000 {
                    format_reset_countdown(remaining as f64)
                } else {
                    "due".to_string()
                }
            }),
    })
}

/// Whether Try again can read the account: it says why its limits could not be read, and
/// `readUsageNow` reads it (a saved, turned-on and signed-in Claude, Codex or Antigravity account,
/// the ones the account panel's Refresh now offers). A hub account is read by its hub's computer on
/// its own schedule, and Cursor, Copilot and Grok Build only with every account.
/// SEE-ALSO: apps/desktop/src/app/window/account_usage/panel.rs (`refreshable`),
/// server/src/accounts/endpoint.rs (`readUsageNow`).
fn can_read_again(row: &Value, account: &Account) -> bool {
    let failed = account
        .usage_error
        .as_deref()
        .is_some_and(|error| !error.trim().is_empty());
    let hub = row.get("hub") == Some(&Value::Bool(true))
        || row
            .get("hubLabel")
            .and_then(Value::as_str)
            .is_some_and(|label| !label.trim().is_empty());
    let status = account.status.as_deref().unwrap_or_default();
    let signed_out = matches!(status, "loginRequired" | "identityChanged")
        || (status == "unavailable"
            && account
                .synced_from
                .as_deref()
                .is_some_and(|from| !from.is_empty()));
    let provider = account.provider.as_deref().unwrap_or_default();
    failed
        && !hub
        && account.registered
        && !account.user_disabled
        && status != "disabled"
        && !signed_out
        && matches!(provider, "claude" | "codex" | "antigravity")
}

/// A limit's name in words: its period ("5 hours", "week", "month"), after its model when it is a
/// model's own limit ("Opus week"). A window with no known period keeps the computer's label.
fn limit_name(window: &UsageWindow) -> String {
    let label = window.label.as_deref().unwrap_or_default().trim();
    let period = match window.limit_window_seconds.filter(|seconds| *seconds > 0.0) {
        Some(seconds) => Some(period_words(seconds)),
        None => match (window.id.as_deref(), label) {
            (Some("fiveHour"), _) | (_, "5h") => Some("5 hours".to_string()),
            (Some("sevenDay"), _) | (_, "7d") => Some("week".to_string()),
            (Some("month"), _) | (_, "Mo") => Some("month".to_string()),
            _ if window.scoped_model().is_some() => Some("week".to_string()),
            _ => None,
        },
    };
    match (window.scoped_model(), period) {
        (Some(model), Some(period)) => format!("{model} {period}"),
        (None, Some(period)) => capitalized(&period),
        (_, None) if !label.is_empty() => label.to_string(),
        (Some(model), None) => model.to_string(),
        (None, None) => "Limit".to_string(),
    }
}

fn period_words(seconds: f64) -> String {
    const HOUR: f64 = 3_600.0;
    const DAY: f64 = 86_400.0;
    if seconds == DAY {
        "day".to_string()
    } else if seconds == 7.0 * DAY {
        "week".to_string()
    } else if seconds >= 28.0 * DAY && seconds <= 31.0 * DAY {
        "month".to_string()
    } else if seconds % DAY == 0.0 {
        format!("{} days", js_number_text(seconds / DAY))
    } else if seconds == HOUR {
        "hour".to_string()
    } else if seconds % HOUR == 0.0 {
        format!("{} hours", js_number_text(seconds / HOUR))
    } else {
        format!("{} minutes", js_number_text((seconds / 60.0).floor()))
    }
}

fn capitalized(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
