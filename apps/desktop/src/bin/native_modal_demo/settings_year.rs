//! Preview fixtures for "Sign in to Claude once a year" (Settings › Accounts): what gxserver
//! answers to `longTokenWizard…`, with made-up accounts and computers.
//!
//! States: `accounts-year-offer` (the card above the accounts), `accounts-year-paused` (stopped
//! halfway), `accounts-year-on`, `accounts-year-ends`, `accounts-year-added` (right after a
//! sign-in), `accounts-year-choose`, `accounts-year-choose-one` (one account, one computer),
//! `accounts-year-approve`, `accounts-year-checking`, `accounts-year-wrong`,
//! `accounts-year-wrong-unknown`, `accounts-year-confirm`, `accounts-year-refused`,
//! `accounts-year-done`, `accounts-year-done-open` (one account's computers),
//! `accounts-year-done-mixed` (eight accounts, some not done), `accounts-year-done-new` (a computer
//! connected since), `accounts-year-back`,
//! `accounts-year-lost` and `accounts-year-lost-checked` (one still works at Claude).
use serde_json::{Value, json};

const MORE: [&str; 4] = ["Agency", "Open source", "Research", "Spare"];

fn in_days(days: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::hours(days * 24 + 2)).to_rfc3339()
}

/// How many accounts are approved, and whether another one's turn it is.
fn progress(state: &str) -> (usize, Option<usize>) {
    match state {
        "accounts-year-approve" | "accounts-year-wrong" => (0, Some(0)),
        "accounts-year-checking" => (1, Some(1)),
        "accounts-year-paused" | "accounts-year-wrong-unknown" | "accounts-year-confirm" => {
            (2, Some(2))
        }
        "accounts-year-refused" => (3, Some(3)),
        "accounts-year-offer"
        | "accounts-year-choose"
        | "accounts-year-choose-one"
        | "accounts-year-added" => (0, None),
        _ => (usize::MAX, None),
    }
}

fn is_mixed(state: &str) -> bool {
    state == "accounts-year-done-mixed"
}

fn is_single(state: &str) -> bool {
    matches!(state, "accounts-year-choose-one" | "accounts-year-added")
}

fn is_ours(account: &Value) -> bool {
    account["provider"] == "claude" && account["status"] != "disabled"
}

/// The accounts themselves: some in all states with a day, and after the wizard its year.
pub(super) fn add_to_accounts(state: &str, data: &mut Value) {
    let Some(accounts) = data["accounts"].as_array_mut() else {
        return;
    };
    if is_mixed(state)
        && let Some(first) = accounts.iter().find(|a| a["provider"] == "claude").cloned()
    {
        for (at, name) in MORE.iter().enumerate() {
            let mut more = first.clone();
            more["id"] = json!(format!("claude-more-{at}"));
            more["name"] = json!(name);
            more["selector"] = json!((at + 6).to_string());
            more["email"] = json!(format!("more{}@example.com", at + 1));
            accounts.push(more);
        }
    }
    if is_single(state) {
        let mut seen = false;
        accounts.retain(|account| {
            account["provider"] != "claude" || !std::mem::replace(&mut seen, true)
        });
    }
    let (approved, _) = progress(state);
    let ends = if state == "accounts-year-ends" {
        29
    } else {
        365
    };
    let ours = accounts.iter_mut().filter(|account| is_ours(account));
    for (at, account) in ours.enumerate() {
        if at >= approved {
            if let Some(days) = [17, 9, 24].get(at) {
                account["signInEndsAt"] = json!(in_days(*days));
                account["signInEndsSoon"] = json!(false);
            }
            continue;
        }
        account["oneYear"] = json!({
            "endsAt": in_days(ends), "endsSoon": ends < 30, "inUse": at == 2,
            "use": if state == "accounts-year-ends" || at > 2 { "now" } else { "keep" },
        });
        if account["status"] != "ready" {
            let at = chrono::Utc::now() + chrono::Duration::minutes(95);
            account["status"] = json!("ready");
            account["usageError"] = Value::Null;
            account["usage"] = json!([
                { "id": "fiveHour", "label": "5h", "usedPercent": 23.0, "limitWindowSeconds": 18_000, "resetsAt": at.to_rfc3339() },
                { "id": "sevenDay", "label": "7d", "usedPercent": 31.0, "limitWindowSeconds": 604_800, "resetsAt": (at + chrono::Duration::days(3)).to_rfc3339() },
            ]);
        }
    }
}

fn computers(state: &str) -> Vec<Value> {
    let mut all = vec![json!({
        "serverId": "studio-pc", "name": "studio-pc", "this": true, "reach": "on", "chosen": true,
    })];
    if !is_single(state) {
        for (id, name, reach) in [
            ("macbook", "MacBook", "on"),
            ("mac-mini", "Mac mini", "older"),
            ("windows-pc", "Windows PC", "off"),
        ] {
            let new = state == "accounts-year-done-new" && id == "windows-pc";
            let (reach, chosen) = if new { ("on", false) } else { (reach, true) };
            all.push(json!({ "serverId": id, "name": name, "reach": reach, "chosen": chosen }));
        }
    }
    all
}

/// The answer to every operation, so a press keeps the state it is shown in.
pub(super) fn answer(state: &str) -> Value {
    let mut data = super::settings_f1::fixture_accounts();
    add_to_accounts(state, &mut data);
    let ids: Vec<Value> = data["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|account| is_ours(account))
        .map(|account| account["id"].clone())
        .collect();
    let (approved, current) = progress(state);
    let ends = if state == "accounts-year-ends" {
        29
    } else {
        365
    };
    let accounts: Vec<Value> = ids
        .iter()
        .enumerate()
        .map(|(at, id)| {
            // One was approved earlier, one was skipped, and one was deleted at Claude.
            let mixed = is_mixed(state).then_some(at);
            let (now, ends) = match mixed {
                Some(5) => ("ready", 321),
                Some(6) => ("none", 0),
                Some(7) => ("ended", 0),
                _ if at < approved => ("ready", ends),
                _ if current == Some(at) => (
                    match state {
                        "accounts-year-checking" => "checking",
                        "accounts-year-wrong" | "accounts-year-wrong-unknown" => "wrongAccount",
                        "accounts-year-confirm" => "confirm",
                        "accounts-year-refused" => "failed",
                        "accounts-year-paused" => "none",
                        _ => "approving",
                    },
                    0,
                ),
                _ if current.is_some() => ("next", 0),
                _ => ("none", 0),
            };
            let has = now == "ready";
            let uses = [
                ("studio-pc", if at == 2 { "oneYear" } else { "standsBy" }),
                ("macbook", if at == 1 { "changing" } else { "oneYear" }),
                ("mac-mini", "older"),
                (
                    "windows-pc",
                    if state == "accounts-year-done-new" {
                        "off"
                    } else {
                        "waiting"
                    },
                ),
            ]
            .map(|(id, state)| {
                // The account that was signed out had no sign-in to lock away.
                let kept = has && id == "macbook" && state == "oneYear" && at != 2;
                json!({
                    "serverId": id,
                    "state": if has { state } else { "off" },
                    "keptUntil": kept.then(|| in_days(17)),
                })
            });
            json!({
                "accountId": id,
                "state": now,
                "authUrl": (now == "approving").then_some("https://claude.ai/oauth/authorize"),
                "other": (now == "wrongAccount").then(|| json!({
                    "accountId": (state == "accounts-year-wrong").then(|| ids.get(1)).flatten(),
                })),
                "endsAt": (ends > 0).then(|| in_days(ends)),
                "endsSoon": ends > 0 && ends <= 30,
                "check": match (state, at) {
                    ("accounts-year-lost-checked", 2) => json!("works"),
                    ("accounts-year-lost-checked", _) => json!("stopped"),
                    _ => Value::Null,
                },
                "computers": uses,
            })
        })
        .collect();
    json!({
        "hidden": false,
        "running": current.is_some() && state != "accounts-year-paused",
        "current": current.and_then(|at| ids.get(at)),
        "round": if current.is_some() { ids.clone() } else { Vec::new() },
        "keep": "studio-pc",
        "accounts": accounts,
        "computers": computers(state),
    })
}
