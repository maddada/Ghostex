//! The early warning before an account runs out (`usageWarning`, server/src/accounts/usage_warning.rs)
//! as a small mark on the Inbox bar, with a menu that says the rest.
//!
//! CDXC:AgentProviders 2027-01-02 DECISION:
//! User, of the big "Claude … is at 72% of its 5-hour window" card over a folded Inbox: "live page on
//! how to make this look better please". They picked "Only a mark on the Inbox bar": no card, "72%
//! used" with a warning sign on the bar, and a press opens a menu over the chat with what happens,
//! when, and every account. The Inbox stays open under it ("Yes"), the actions stand there by name
//! instead of behind "Choose what to do" ("Yes, show the action itself"), and "keep the menu with
//! multiple things there / 1 of them should be use a reset but only when the resets available for
//! one of my claude accounts is relevant". Supersedes, for this warning only, the card with one
//! dropdown of 2026-11-27 (Q5296, account_wait.rs `menu_item`), which the out-of-usage card keeps.
//! The mark travels as `workDock.usageMark`, so an Inbox bar stands for it even when the Inbox is
//! empty, and the notice itself is never drawn (`gates::notice_visible`).
//! SEE-ALSO: apps/desktop/src/app/native_chat/work_cards/usage_mark.rs,
//! apps/mobile/app/src/chat/native/cards/UsageMark.tsx.

use serde_json::{json, Map, Value};

use super::account_wait::{blocked_reasons, fix_item, menu_item, AccountFix, USAGE_WARNING_KIND};
use crate::document::{Document, SharedValue};
use crate::extras::save_markdown_paths::civil_from_days;
use crate::jstime::parse_iso_millis;
use crate::menus::accounts_data::mask_account_text;
use crate::questions::gates;
use crate::state::{ChatContext, ChatState};
use ghostex_gx_protocol::Tri;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
/// From Thursday, the day of 1 January 1970.
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

/// Whether a notice of this kind is the Inbox bar's mark instead of a card.
pub fn is_mark(kind: &str) -> bool {
    kind == USAGE_WARNING_KIND
}

/// Puts the mark into `workDock`, last of what is added to it.
pub fn add(state: &ChatState, context: &ChatContext, document: &mut Document) {
    let Some(mark) = project(state, context) else {
        return;
    };
    let mut dock = match &document.work_dock {
        Tri::Value(dock) if dock.is_object() => (**dock).clone(),
        _ => crate::extras::dock_stack::empty_dock(),
    };
    dock["usageMark"] = mark;
    document.work_dock = Tri::Value(SharedValue::from(dock));
}

fn project(state: &ChatState, context: &ChatContext) -> Option<Value> {
    let notice = state.session.terminal_notice.as_ref()?;
    if !notice["kind"].as_str().is_some_and(is_mark) || !gates::notice_current(state) {
        return None;
    }
    let facts = notice["usageWarning"].as_object()?;
    let mut mark = mark(facts, state.core.hide_account_emails, context);
    // gxserver from before it counted the chats that stop: its own sentence.
    if mark["line"].is_null() {
        mark["line"] = notice["detail"].clone();
    }
    // A choice is on its way to gxserver.
    mark["busy"] = json!(state.questions.answering);
    Some(mark)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn mark(facts: &Map<String, Value>, hide_account_emails: bool, context: &ChatContext) -> Value {
    let name = |value: &str| {
        if hide_account_emails {
            mask_account_text(value)
        } else {
            value.to_string()
        }
    };
    let all = Value::Object(facts.clone());
    let account = text(&all, "account").map(&name).unwrap_or_default();
    let provider = match text(&all, "provider") {
        Some("codex") => "Codex",
        Some("grok") => "Grok",
        _ => "Claude",
    };
    let used = all["usedPercent"].as_f64().unwrap_or(0.0).floor();
    let until = text(&all, "resetsAt").and_then(|at| moment(at, context));
    let mut accounts = vec![json!({
        "name": account,
        "state": match text(&all, "window") {
            Some("week") => format!("{used}% of its week"),
            Some("5-hour window") => format!("{used}% of its 5 hours"),
            Some(window) => format!("{used}% of its {window}"),
            None => format!("{used}% used"),
        },
        "low": true,
    })];
    for entry in all["blocked"].as_array().into_iter().flatten() {
        let Some(account) = text(entry, "account") else {
            continue;
        };
        accounts.push(json!({ "name": name(account), "state": standing(entry, context) }));
    }
    json!({
        "label": format!("{used}% used"),
        // Where the bar is short.
        "short": format!("{used}%"),
        "title": format!("{provider} {account} is {used}% used"),
        "line": line(&all, until.as_deref()),
        "accountsTitle": format!("Your {provider} accounts"),
        "accounts": accounts,
        "actionMenu": { "items": items(facts, &name) },
    })
}

/// "At 100%, this coordinator and 29 threads pause until 8:00 AM."
fn line(facts: &Value, until: Option<&str>) -> Option<String> {
    let threads = facts["threads"].as_u64()?;
    let until = until.map(|at| format!(" until {at}")).unwrap_or_default();
    Some(match (facts["coordinator"] == true, threads) {
        (true, 0) => format!("At 100%, this coordinator pauses{until}."),
        (true, 1) => format!("At 100%, this coordinator and 1 thread pause{until}."),
        (true, n) => format!("At 100%, this coordinator and {n} threads pause{until}."),
        (false, 0) => "At 100%, its threads go on with another model.".to_string(),
        (false, 1) => format!("At 100%, 1 of its threads pauses{until}."),
        (false, n) => format!("At 100%, {n} of its threads pause{until}."),
    })
}

/// What keeps another account from taking over, in a few words.
fn standing(entry: &Value, context: &ChatContext) -> String {
    match text(entry, "why").unwrap_or_default() {
        "full" => {
            let what = limit_name(text(entry, "limit").unwrap_or_default());
            match text(entry, "resetsAt").and_then(|at| moment(at, context)) {
                Some(at) => format!("{what} full until {at}"),
                None => format!("{what} full"),
            }
        }
        "off" => "Turned off here".to_string(),
        "signIn" if entry["here"] == false => "Not signed in here".to_string(),
        "signIn" => "Signed out".to_string(),
        "manual" if entry["room"] == true => "Has room, manual only".to_string(),
        "manual" => "Manual only".to_string(),
        _ => "No usage reading".to_string(),
    }
}

/// A limit by the words people use: gxserver sends a window's label or its model.
fn limit_name(limit: &str) -> &str {
    match limit {
        "7d" => "Week",
        "5h" => "5 hours",
        "" => "Limit",
        other => other,
    }
}

/// The menu's choices: an account that can take over now, what makes another one usable, a reset
/// that would help, then Settings and Not now.
fn items(facts: &Map<String, Value>, name: &impl Fn(&str) -> String) -> Vec<Value> {
    let (_, fixes) = blocked_reasons(facts, name);
    let coordinator = facts.get("coordinator") == Some(&Value::Bool(true));
    let entry_of = |fix: &AccountFix| {
        facts["blocked"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["accountId"] == fix.account_id.as_str())
    };
    // CDXC:AgentProviders 2026-12-05 DECISION:
    // User, of the warning on m7-arch (2026-12-03): it "didn't offer switching to those accounts
    // that were signed in". A signed-in account Ghostex can't pick by itself comes first as
    // "Switch to 70", the account panel's own switch (`accountUse`). It switches the card's
    // session, so it is offered only on the coordinator's own account. Narrowed 2026-12-05: skip
    // accounts out on the model you actually use; gxserver names such an account `full`
    // (server/src/accounts/limit_wait.rs), so none of those gets here. One with room that is manual
    // only is "Use SP for this coordinator", which never happens on its own (Q5298).
    let mut items: Vec<Value> = Vec::new();
    if coordinator {
        let (unread, manual): (Vec<&AccountFix>, Vec<&AccountFix>) = fixes
            .iter()
            .filter(|fix| fix.kind == "accountUse")
            .partition(|fix| entry_of(fix).is_some_and(|entry| entry["why"] == "unread"));
        items.extend(unread.into_iter().map(fix_item));
        for fix in manual {
            let mut item = fix_item(fix);
            if let Some(account) = entry_of(fix).and_then(|entry| text(entry, "account")) {
                item["label"] = json!(format!("Use {} for this coordinator", name(account)));
            }
            items.push(item);
        }
    }
    items.extend(
        fixes
            .iter()
            .filter(|fix| fix.kind != "accountUse")
            .map(fix_item),
    );
    items.extend(facts.get("reset").and_then(|reset| reset_item(reset, name)));
    items.push(menu_item(
        "openAccountsSettings",
        "Open Accounts settings",
        "openAccountsSettings",
        None,
    ));
    items.push(menu_item(
        "dismissUsageWarning",
        "Not now",
        "restartAgent",
        Some(json!({ "kind": "restartAgent", "actionId": "dismissUsageWarning" })),
    ));
    items
}

/// "Use a reset on Studio", which asks once more in its own row before it is spent. gxserver only
/// sends a reset that would help (usage_warning.rs `useful_reset`).
fn reset_item(reset: &Value, name: &impl Fn(&str) -> String) -> Option<Value> {
    let (account, account_id) = (text(reset, "account")?, text(reset, "accountId")?);
    let (credit, request) = (text(reset, "creditId")?, text(reset, "requestId")?);
    let kind = match text(reset, "scope") {
        Some(model) => format!("a {model} reset"),
        None => "a reset".to_string(),
    };
    let mut item = menu_item(
        &format!("useReset:{account_id}"),
        &format!("Use {kind} on {}", name(account)),
        "useReset",
        Some(json!({
            "kind": "useReset",
            "accountId": account_id,
            "creditId": credit,
            "requestId": request,
        })),
    );
    let clears: Vec<String> = reset["clears"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|limit| match limit {
            "7d" => "week".to_string(),
            other => limit_name(other).to_string(),
        })
        .collect();
    let left = match reset["leftAfter"].as_u64().unwrap_or(0) {
        0 => "None left after this.".to_string(),
        n => format!("{n} left after this."),
    };
    item["description"] = json!(match clears.split_last() {
        None => left,
        Some((only, [])) => format!("Clears its {only}. {left}"),
        Some((last, rest)) => format!("Clears its {} and {last}. {left}", rest.join(", ")),
    });
    item["confirm"] = json!(true);
    item["confirmLabel"] = json!("Use this reset now?");
    Some(item)
}

/// `8:00 AM` today, `tomorrow, 8:00 AM`, `Mon, 9:00 AM` within the week, else `Oct 18, 2:00 PM`;
/// `None` once it is past.
fn moment(at: &str, context: &ChatContext) -> Option<String> {
    const DAY: f64 = 86_400_000.0;
    let at = parse_iso_millis(at, context.utc_offset_minutes).filter(|at| *at > context.now_ms)?;
    let offset = f64::from(context.utc_offset_minutes) * 60_000.0;
    let day = ((at + offset) / DAY).floor() as i64;
    let today = ((context.now_ms + offset) / DAY).floor() as i64;
    let minute = ((at + offset - day as f64 * DAY) / 60_000.0).floor() as u32;
    let clock = context.clock_format.clock(minute / 60, minute % 60);
    Some(match day - today {
        0 => clock,
        1 => format!("tomorrow, {clock}"),
        2..=6 => format!("{}, {clock}", WEEKDAYS[day.rem_euclid(7) as usize]),
        _ => {
            let (_, month, date) = civil_from_days(day);
            let month = MONTHS
                .get(usize::try_from(month - 1).unwrap_or_default())
                .copied()
                .unwrap_or_default();
            format!("{month} {date}, {clock}")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-11 12:00 in Dubai, a Sunday.
    fn context() -> ChatContext {
        ChatContext {
            now_ms: parse_iso_millis("2026-10-11T08:00:00Z", 0).unwrap(),
            ..ChatContext::default()
        }
        .with_utc_offset_minutes(240)
    }

    fn made(facts: Value) -> Value {
        mark(facts.as_object().unwrap(), false, &context())
    }

    fn labels(mark: &Value) -> Vec<&str> {
        mark["actionMenu"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["label"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn says_what_pauses_and_how_every_account_stands() {
        let mark = made(json!({
            "provider": "claude", "account": "Garden", "usedPercent": 72.6, "window": "5-hour window",
            "resetsAt": "2026-10-11T14:00:00Z", "coordinator": true, "threads": 29,
            "blocked": [
                { "account": "Home", "accountId": "h", "why": "signIn", "here": true },
                { "account": "Studio", "accountId": "s", "why": "full", "limit": "7d",
                  "resetsAt": "2026-10-14T05:00:00Z" },
                { "account": "Team", "accountId": "t", "why": "full", "limit": "Fable" },
            ],
        }));
        assert_eq!(mark["label"], "72% used");
        assert_eq!(mark["title"], "Claude Garden is 72% used");
        assert_eq!(
            mark["line"],
            "At 100%, this coordinator and 29 threads pause until 6:00 PM."
        );
        let states: Vec<&str> = mark["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|account| account["state"].as_str().unwrap())
            .collect();
        assert_eq!(
            states,
            [
                "72% of its 5 hours",
                "Signed out",
                "Week full until Wed, 9:00 AM",
                "Fable full"
            ]
        );
        assert_eq!(
            labels(&mark),
            ["Sign in Home", "Open Accounts settings", "Not now"]
        );
    }

    /// The accounts m7-arch had on 2026-12-03: a signed-in one offered by name to switch to.
    #[test]
    fn offers_accounts_by_name_and_only_on_the_coordinators_own() {
        let blocked = json!([
            { "account": "70", "accountId": "claude-70", "why": "unread" },
            { "account": "71", "accountId": "claude-71", "why": "off" },
            { "account": "SP", "accountId": "claude-sp", "why": "manual", "room": true },
        ]);
        assert_eq!(
            labels(&made(
                json!({ "account": "MS", "coordinator": true, "threads": 0, "blocked": blocked })
            )),
            [
                "Switch to 70",
                "Use SP for this coordinator",
                "Turn on 71",
                "Open Accounts settings",
                "Not now"
            ]
        );
        // On a thread's account the switch would move the coordinator, so it isn't offered.
        assert_eq!(
            labels(&made(
                json!({ "account": "MS", "coordinator": false, "threads": 1, "blocked": blocked })
            )),
            ["Turn on 71", "Open Accounts settings", "Not now"]
        );
    }

    #[test]
    fn a_reset_asks_first_and_says_what_it_clears() {
        let mark = made(json!({
            "account": "Garden", "coordinator": true, "threads": 2, "blocked": [],
            "reset": { "account": "Studio", "accountId": "s", "creditId": "c", "requestId": "r",
                       "scope": null, "clears": ["5h", "7d", "Fable"], "leftAfter": 1 },
        }));
        let item = &mark["actionMenu"]["items"][0];
        assert_eq!(item["label"], "Use a reset on Studio");
        assert_eq!(
            item["description"],
            "Clears its 5 hours, week and Fable. 1 left after this."
        );
        assert_eq!(item["confirm"], true);
        assert_eq!(item["answer"]["creditId"], "c");
    }
}
