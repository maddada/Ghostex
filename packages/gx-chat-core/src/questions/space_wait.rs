//! What the usage-limit card says in a chat whose Space has accounts of its own (Ghostex Flow)
//! when none of them can take it: which Space, when the first one is back, and the accounts
//! outside the Space the user can let this chat go on with. Ghostex never picks one of those.
//! SEE-ALSO: server/src/accounts/space_pool.rs (`add_card_facts`), account_wait.rs.

use serde_json::{Map, Value};

use super::account_wait::{AccountFix, WaitWords};

/// When the chat goes on, in the two forms the sentences need.
pub(super) struct Reset<'a> {
    /// "6:00 PM"
    pub(super) short: &'a str,
    /// "at 6:00 PM"
    pub(super) at: &'a str,
}

/// The Space `wait` is about, when it is about one.
pub(super) fn space_name(wait: &Map<String, Value>) -> Option<&str> {
    let name = wait.get("space")?.get("name")?.as_str()?.trim();
    (!name.is_empty()).then_some(name)
}

/// `why` and `fixes` are account_wait.rs `blocked_reasons` without the accounts that are only full.
pub(super) fn words(
    wait: &Map<String, Value>,
    space: &str,
    provider: &str,
    reset: Option<Reset<'_>>,
    mut why: Vec<String>,
    mut fixes: Vec<AccountFix>,
    name: &impl Fn(&str) -> String,
) -> WaitWords {
    let text = |key: &str| {
        let value = wait.get(key).and_then(Value::as_str).map(str::trim);
        value.filter(|value| !value.is_empty())
    };
    let others = others(wait, name);
    for fix in &mut fixes {
        if fix.kind == "accountUse" {
            fix.label = fix.label.replace(" for this session", " for this chat");
        }
    }
    why.extend(away(wait, space, name));
    let why = match why.as_slice() {
        [] => None,
        [only] => Some(format!("{only}.")),
        [rest @ .., last] => Some(format!("{} and {last}.", rest.join(", "))),
    };
    if wait.get("held").and_then(Value::as_bool) == Some(true) {
        let why = why.unwrap_or_else(|| "None of its accounts can be used right now.".to_string());
        let or = match others.is_empty() {
            true => "",
            false => ", or now with another account",
        };
        return WaitWords {
            title: format!("No {space} account works here"),
            detail: format!("{why} This chat starts once a {space} account can be used{or}."),
            action: None,
            fixes,
            others,
        };
    }
    let when = match (&reset, text("account")) {
        (Some(reset), Some(account)) => format!(
            "This chat goes on {}, when {} has room again.",
            reset.at,
            name(account)
        ),
        (Some(reset), None) => format!("This chat goes on {}.", reset.at),
        (None, _) => format!("This chat goes on once a {space} account has room."),
    };
    if text("acknowledgedAt").is_some() {
        return WaitWords {
            title: match &reset {
                Some(reset) => format!("Waiting until {}", reset.short),
                None => format!("Waiting for a {space} account"),
            },
            detail: match others.is_empty() {
                true => when,
                false => format!("{when} To go on now, use another account."),
            },
            action: None,
            fixes: Vec::new(),
            others,
        };
    }
    // Only Fable has a limit of its own (account_wait.rs, 2026-12-09).
    let title = match text("model") {
        Some(model) if model.to_ascii_lowercase().contains("fable") => {
            format!("No {space} account has room for {model}")
        }
        _ => format!("{space} is out of {provider} usage"),
    };
    let detail = match (why, others.is_empty()) {
        (Some(why), _) => format!("{why} {when}"),
        (None, true) => format!("{when} No other account has room right now."),
        (None, false) => format!("{when} To go on now, use another account."),
    };
    WaitWords {
        title,
        detail,
        action: None,
        fixes,
        others,
    }
}

/// "Use Personal once": the accounts outside the Space that have room, each used only when the
/// user picks it. One whose chats never leave it can't be used just once.
fn others(wait: &Map<String, Value>, name: &impl Fn(&str) -> String) -> Vec<AccountFix> {
    let listed = wait.get("others").and_then(Value::as_array);
    let field = |entry: &Value, key: &str| {
        let value = entry.get(key).and_then(Value::as_str).map(str::trim);
        value.filter(|value| !value.is_empty()).map(str::to_string)
    };
    listed
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let account = name(&field(entry, "account")?);
            let once = entry.get("stays").and_then(Value::as_bool) != Some(true);
            Some(AccountFix {
                label: match once {
                    true => format!("Use {account} once"),
                    false => format!("Use {account} for this chat"),
                },
                kind: "accountUse".to_string(),
                account_id: field(entry, "accountId")?,
                once,
            })
        })
        .collect()
}

/// The Space's accounts this computer has never seen. One without a name of its own (its email is
/// not kept with the Space) is only counted.
fn away(wait: &Map<String, Value>, space: &str, name: &impl Fn(&str) -> String) -> Option<String> {
    let listed = wait.get("away")?.as_array()?;
    let (mut who, unnamed): (Vec<String>, Vec<String>) = listed
        .iter()
        .filter_map(Value::as_str)
        .map(|account| name(account.trim()))
        .partition(|account| !account.is_empty());
    match (unnamed.len(), who.is_empty()) {
        (0, _) => {}
        (1, true) => who.push(format!("{space}\u{2019}s account")),
        (count, true) => who.push(format!("{count} {space} accounts")),
        (count, false) => who.push(format!("{count} more")),
    }
    let one = listed.len() == 1;
    let verb = if one { "isn\u{2019}t" } else { "aren\u{2019}t" };
    let who = match who.split_last()? {
        (last, []) => last.clone(),
        (last, rest) => format!("{} and {last}", rest.join(", ")),
    };
    Some(format!("{who} {verb} signed in on this computer"))
}
