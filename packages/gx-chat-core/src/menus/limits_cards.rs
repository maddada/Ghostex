//! The Limits view's cards (the computer's Usage > Limits and the phone's Limits tab): each
//! account's limits as what is used, every limit the same row, in the order the user arranged them
//! (`limits_cards_in_order`), the cards closest to a limit first until then.
//!
//! CDXC:AgentProviders 2026-12-06 DECISION:
//! User, on the Limits options page: Q687 "A cards, one list each": one card per account, sorted by
//! how close it is to a limit, every limit the same row (name, bar, % used, reset) with no big
//! number, in the order the computer lists them. Earlier: "we should show it not as 99% left. We
//! should show how much is used instead ... I need all of the bars to be aligned". A bar fills with
//! what is used, and a used-up or nearly used-up limit is marked with weight and the words "Used
//! up", never a colour. Supersedes Q442 (the closest limit as a big number), Q443 (show what is
//! left) and Q444 (warm bars at 15% or less left); Q446 stands: the phone's Limits tab gets the same
//! design, so the order, the names and the maths live here for both.
//! Q688 "A list of resets in the card", with "don't show 'Show' word there just the chevron down is
//! enough": the card's "N limit resets left" opens, with a chevron alone, the account's resets
//! (when each expires, each with its own Use), and Use asks "Use this reset now?" in place, saying
//! what it clears and how many resets are left after (`LimitReset::confirm`).
//! SEE-ALSO: apps/desktop/src/app/window/usage_window/limits.rs (the computer's cards),
//! apps/mobile/app/src/usage/ (the phone's cards, through gx-chat-wasm's `limitsCards`),
//! packages/gx-protocol/src/limit_resets.rs (which limits a reset clears, and whether it helps now).

use ghostex_gx_protocol::limit_resets;
use serde::Serialize;
use serde_json::Value;

use crate::jsnum::{js_number as js_number_text, js_round};
use crate::menus::accounts_data::{format_reset_countdown, Account, UsageWindow};

/// A limit at or over this many percent used is nearly used up.
pub const NEARLY_USED_UP_PERCENT: f64 = 85.0;

/// One limit on a card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitBar {
    /// "5 hours", "Week", "Month", "Opus week", "Claude/GPT 5 hours".
    pub name: String,
    /// What is used, 0 to 100, rounded: how far the bar fills. 99 at most until it is used up.
    pub used: f64,
    /// "31%", or "Used up".
    pub value: String,
    /// The provider reports it fully used.
    pub used_up: bool,
    /// At or over `NEARLY_USED_UP_PERCENT` used (also true when used up).
    pub nearly_used_up: bool,
    /// The bare countdown ("2h 36m"), "due" under a minute, absent without a reset time.
    pub reset_in: Option<String>,
}

/// One account's card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsCard {
    /// The account's position in the rows given.
    pub index: usize,
    /// The account's name in the user's saved order (`limits_card_key`), empty when it has none.
    pub key: String,
    /// The account's limits, in the order the computer lists them; empty when none could be read.
    pub limits: Vec<LimitBar>,
    /// No limit could be read and Try again (`readUsageNow`) can read this account (Q445).
    pub try_again: bool,
    /// How many limit resets the account has (`resetCredits`), absent when it reports none.
    pub resets_left: Option<u64>,
    /// "Fable" when every reset it has is only for Fable, shown beside how many are left.
    pub resets_for: Option<String>,
    /// The resets it can use, soonest expiring first (`resetCreditDetails`); empty when the
    /// computer sent no details.
    pub resets: Vec<LimitReset>,
}

/// One limit reset on a card's list.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitReset {
    /// "<id>#<n>": tells apart the resets of one grant, which share its id.
    pub key: String,
    /// The reset's id, which `redeemReset` takes as `creditId`.
    pub id: String,
    /// When it expires (RFC 3339), for the local date under the countdown.
    pub expires_at: Option<String>,
    /// The bare countdown to its expiry ("2d 4h"), absent without one.
    pub expires_in: Option<String>,
    /// Why it may not work now ("Only works once you reach a usage limit.").
    pub note: Option<String>,
    /// "Fable" for a reset that only covers Fable, absent for one that covers all usage
    /// (gxserver's `scope`, accounts/claude_resets.rs): the word shown beside it and in its
    /// "Use this Fable reset now?".
    pub scope: Option<String>,
    /// The body of its "Use this reset now?": that it only resets one model's limit when that
    /// wouldn't help now, what it clears, when that would reset by itself,
    /// and how many resets are left after it.
    pub confirm: String,
}

impl LimitsCard {
    /// How much of its most used limit is used, or `None` without a readable limit.
    fn most_used(&self) -> Option<f64> {
        self.limits.iter().map(|bar| bar.used).reduce(f64::max)
    }
}

/// The cards for `rows` (each an account with its `usage` windows): accounts with readable limits
/// first, closest to a limit first (ties keep the rows' order), then the ones without.
pub fn limits_cards(rows: &[Value], now_ms: i64) -> Vec<LimitsCard> {
    limits_cards_in_order(rows, now_ms, &[])
}

/// The name an account goes by in the saved Limits order: the row's `limitsKey` when the client set
/// one (the computer's Limits names a card shown from several computers by the copy it shows),
/// else `<provider>:<id>`, the same on every computer and client since gxserver derives the id from
/// the login. Empty when the row has neither.
pub fn limits_card_key(row: &Value) -> String {
    let field = |name: &str| {
        row.get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
    };
    if !field("limitsKey").is_empty() {
        return field("limitsKey").to_string();
    }
    match (field("provider"), field("id")) {
        ("", _) | (_, "") => String::new(),
        (provider, id) => format!("{provider}:{id}"),
    }
}

/// CDXC:AgentProviders 2026-12-08 DECISION:
/// User, on the Limits cards: "allow people to rearrange them and this needs to be saved on main
/// machine and shared with others". The cards come in `order`, the keys (`limits_card_key`) the
/// user arranged them in, which the computer's gxserver keeps (`limitsOrder` on agentAccounts) so
/// every client of that computer shows the same order; an account the order does not name (a new
/// one, or every account before the user moves a card) comes after, closest to a limit first as
/// Q687 has it. Supersedes Q687's "closest to a limit first" only for the cards the user placed.
/// SEE-ALSO: server/src/accounts/limits_order.rs (where it is saved),
/// apps/desktop/src/app/window/usage_window/limits_drag.rs and apps/mobile/app/src/usage/ (the
/// drag that saves it).
pub fn limits_cards_in_order(rows: &[Value], now_ms: i64, order: &[String]) -> Vec<LimitsCard> {
    let mut cards: Vec<LimitsCard> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let account = Account::from_value(row);
            let named: Vec<(&UsageWindow, LimitBar)> = account
                .usage
                .iter()
                .filter_map(|window| limit_bar(window, now_ms).map(|bar| (window, bar)))
                .collect();
            let resets = limit_resets(row, &account, &named, now_ms);
            let limits: Vec<LimitBar> = named.into_iter().map(|(_, bar)| bar).collect();
            LimitsCard {
                index,
                key: limits_card_key(row),
                try_again: limits.is_empty() && can_read_again(row, &account),
                limits,
                resets_left: row.get("resetCredits").and_then(Value::as_u64),
                resets_for: row["resetCreditDetails"]
                    .as_array()
                    .and_then(|credits| limit_resets::all_for(credits))
                    .map(str::to_string),
                resets,
            }
        })
        .collect();
    cards.sort_by(|a, b| match (a.most_used(), b.most_used()) {
        (Some(a), Some(b)) => b.total_cmp(&a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    if !order.is_empty() {
        let place = |card: &LimitsCard| {
            (!card.key.is_empty())
                .then(|| order.iter().position(|key| *key == card.key))
                .flatten()
                .unwrap_or(usize::MAX)
        };
        cards.sort_by_key(place);
    }
    cards
}

fn limit_bar(window: &UsageWindow, now_ms: i64) -> Option<LimitBar> {
    let raw = window.used_percent.filter(|used| used.is_finite())?;
    let used_up = raw >= 100.0;
    // 99.6% rounds to 100 but is not used up: it stays a 99 so "100%" only ever means "Used up".
    let used = if used_up {
        100.0
    } else {
        js_round(raw.clamp(0.0, 100.0)).min(99.0)
    };
    Some(LimitBar {
        name: limit_name(window),
        used,
        value: if used_up {
            "Used up".to_string()
        } else {
            format!("{}%", js_number_text(used))
        },
        used_up,
        nearly_used_up: used >= NEARLY_USED_UP_PERCENT,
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

/// The account's resets, soonest expiring first, each keyed as the computer's account pop-up keys
/// them (account_usage/data.rs `credit_keys`).
fn limit_resets(
    row: &Value,
    account: &Account,
    named: &[(&UsageWindow, LimitBar)],
    now_ms: i64,
) -> Vec<LimitReset> {
    let mut credits: Vec<&Value> = row
        .get("resetCreditDetails")
        .and_then(Value::as_array)
        .map(|credits| credits.iter().collect())
        .unwrap_or_default();
    let expiry = |credit: &Value| {
        credit
            .get("expiresAt")
            .and_then(Value::as_str)
            .and_then(crate::menus::time::parse_iso_millis)
    };
    credits.sort_by_key(|credit| expiry(credit).unwrap_or(i64::MAX));
    let left_after = credits.len().saturating_sub(1);
    let mut seen = std::collections::HashMap::<String, usize>::new();
    credits
        .into_iter()
        .filter_map(|credit| {
            let id = credit.get("id").and_then(Value::as_str)?.to_string();
            let count = seen.entry(id.clone()).or_default();
            *count += 1;
            let clears = credit.get("clears").and_then(Value::as_array).map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<&str>>()
            });
            Some(LimitReset {
                key: format!("{id}#{count}"),
                expires_at: credit
                    .get("expiresAt")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                expires_in: expiry(credit)
                    .map(|at| at - now_ms)
                    .filter(|remaining| *remaining > 0)
                    .map(|remaining| format_reset_countdown(remaining as f64)),
                note: credit
                    .get("note")
                    .and_then(Value::as_str)
                    .filter(|note| !note.trim().is_empty())
                    .map(str::to_string),
                scope: limit_resets::scope(credit).map(str::to_string),
                confirm: [
                    limit_resets::only_resets_line(row, credit),
                    Some(confirm_words(account, named, clears.as_deref(), left_after)),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" "),
                id,
            })
        })
        .collect()
}

/// "Clears Week and Fable week now. Without it, Fable week resets by itself in 17h 29m. No resets
/// left after this." A Claude reset names the limits it clears (`clears`, in Anthropic's names); a
/// Codex reset clears all of them; a reset from a computer too old to say names none.
fn confirm_words(
    account: &Account,
    named: &[(&UsageWindow, LimitBar)],
    clears: Option<&[&str]>,
    left_after: usize,
) -> String {
    let cleared: Option<Vec<&LimitBar>> = match clears {
        Some(names) => Some(
            named
                .iter()
                .filter(|(window, _)| {
                    let id = window.id.as_deref().unwrap_or_default();
                    names
                        .iter()
                        .any(|name| limit_resets::names_limit(name, id, window.scoped_model()))
                })
                .map(|(_, bar)| bar)
                .collect::<Vec<&LimitBar>>(),
        ),
        None if account.provider.as_deref() == Some("codex") => {
            Some(named.iter().map(|(_, bar)| bar).collect())
        }
        None => None,
    }
    .filter(|bars| !bars.is_empty());
    let mut words = Vec::new();
    match &cleared {
        Some(bars) => {
            let names: Vec<&str> = bars.iter().map(|bar| bar.name.as_str()).collect();
            words.push(format!("Clears {} now.", joined(&names)));
            let soonest = bars
                .iter()
                .filter_map(|bar| bar.reset_in.as_ref().map(|reset_in| (bar, reset_in)))
                .max_by(|a, b| a.0.used.total_cmp(&b.0.used));
            if let Some((bar, reset_in)) = soonest {
                words.push(if reset_in == "due" {
                    format!("Without it, {} resets by itself now.", bar.name)
                } else {
                    format!("Without it, {} resets by itself in {reset_in}.", bar.name)
                });
            }
        }
        None => words.push("Clears this account's limits now.".to_string()),
    }
    words.push(match left_after {
        0 => "No resets left after this.".to_string(),
        1 => "1 limit reset left after this.".to_string(),
        count => format!("{count} limit resets left after this."),
    });
    words.join(" ")
}

/// "Week", "Week and Fable week", "5 hours, Week and Fable week".
fn joined(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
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
