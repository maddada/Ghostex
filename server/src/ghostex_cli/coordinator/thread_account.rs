//! Which saved account `ghostex coordinator start-thread` starts a Claude or Codex thread on when
//! no `--account` is given: the signed-in account of that agent with the most room left.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User, asked about the weekly cap ("Keep every account under", `setup weekly-cap`, `--max-weekly`), which skipped accounts at or over a share of their weekly limit: "I don't see a point with this setting. Just remove it." So start-thread has no cap: it picks by most room, however full an account's week is. A cap an older client saves or sends is ignored (coordinators/settings.rs). Supersedes the cap half of the two 2026-12-01 decisions below.
//!
//! CDXC:Coordinators 2026-12-01 DECISION:
//! Issue #970 (@aliyy-create): a coordinator started a thread without --account and it landed on
//! Codex #4 at 22% weekly while Codex #1 sat at 0%: the Account for new sessions rule (Auto) ranks
//! by remaining room per hour to reset, from whatever reading Ghostex last kept. start-thread now
//! reads the accounts fresh (a reading older than two minutes is read again), picks the usable
//! account with the most room (the fuller of its 5h and weekly windows decides, then the weekly
//! one, then the lower number), and names the pick and why in its receipt. It leaves the choice to
//! Ghostex when the user pinned an account for new sessions in Settings, when the agent runs on
//! its own login, and when no account has a reading. A workspace's own accounts stay its pool.
//!
//! CDXC:Coordinators 2026-12-01 DECISION:
//! Ghostex PM, reviewing PR #992: "start-thread should only pick by most room when the user's
//! 'Account for new sessions' rule is Auto (or unset). If they chose Most used, Soonest reset or
//! Same as last session, that's their explicit choice: keep it, … and say so in the receipt's
//! account field." Most limit remaining is most room already, so it is picked like Auto. With one
//! of those three rules the thread starts on the account the rule picks (the roster's
//! `defaultAccounts`). The receipt names the rule.
//! SEE-ALSO: server/src/accounts/default_account.rs (the Account for new sessions rule),
//! server/src/ghostex_cli/coordinator/usage_room.rs (status's Usage room, the same "usable" rule),
//! server/src/coordinators/playbook.md ("Usage room").

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::ghostex_cli::agents;

/// What start-thread does about the account.
#[derive(Debug, PartialEq)]
pub(super) enum Choice {
    /// Start on this account (`number`), for this reason; `rule` names the user's Account for new
    /// sessions rule when the pick follows it.
    Picked {
        number: String,
        why: String,
        rule: Option<&'static str>,
    },
    /// Leave it to Ghostex's Account for new sessions rule, saying why.
    Left {
        why: String,
        rule: Option<&'static str>,
    },
    /// Start on the coordinator's own account (`number`): it is set to Manual (rigid).
    Coordinator { number: String, why: String },
    /// Nothing to say: the agent has no saved accounts to choose from.
    Nothing,
}

/// The coordinator's own account, when its session (`reply`, `/api/agentAccounts` `session`) runs
/// the thread's agent (`provider`) on an account set to Manual (rigid) that can start a session:
/// the thread starts there instead of on the account with the most room.
///
/// CDXC:AgentProviders 2026-12-15 DECISION:
/// User (W477): "when it's set on a coordinator then all sub agents of that coordinator use that acc by default (unless another is specified or another agent is used that doesn't have tht account like coordinator is claue with sp for example and i say use gemini worker then it's fine to use any gemini worker agent in that case)". So `--account` still wins, a thread on another agent picks as before, and a rigid account that is turned off, refused or signed out is not passed on (the thread could not start there). One out of usage is: the thread waits for its reset, as a rigid account's sessions do. Supersedes, for this case, the 2026-11-22 rule that a coordinator never starts threads on a manual account by itself (accounts/launch.rs `requested_account`).
pub(super) fn coordinator_rigid(provider: &str, label: &str, reply: &Value) -> Option<Choice> {
    let session = &reply["session"];
    if session["provider"].as_str() != Some(provider) {
        return None;
    }
    let id = session["accountId"].as_str()?;
    let row = reply["accounts"]
        .as_array()?
        .iter()
        .find(|row| row["id"].as_str() == Some(id))?;
    if row["rigid"] != true
        || row["userDisabled"] == true
        || !row["disabledReason"].is_null()
        || row["status"] == "loginRequired"
    {
        return None;
    }
    let number = row["selector"].as_str().filter(|n| !n.is_empty())?;
    Some(Choice::Coordinator {
        number: number.to_string(),
        why: format!(
            "the coordinator runs on {label} #{number}, set to Manual (rigid), so its threads of the same agent start there"
        ),
    })
}

/// One candidate account as the pick weighs it.
struct Candidate {
    id: String,
    number: String,
    /// The 5h window's percent used, `None` without one.
    short: Option<f64>,
    /// The fullest window longer than 5h (the weekly one), `None` without one.
    weekly: Option<f64>,
}

impl Candidate {
    fn read(&self) -> bool {
        self.short.is_some() || self.weekly.is_some()
    }

    /// The fuller of its windows: what runs out first.
    fn fullest(&self) -> f64 {
        self.short.unwrap_or(0.0).max(self.weekly.unwrap_or(0.0))
    }

    fn slot(&self) -> u64 {
        self.number.parse().unwrap_or(u64::MAX)
    }

    /// "#1 (5h 3%, weekly 0%)".
    fn words(&self, label: &str) -> String {
        let mut windows = Vec::new();
        if let Some(short) = self.short {
            windows.push(format!("5h {}%", short.round()));
        }
        if let Some(weekly) = self.weekly {
            windows.push(format!("weekly {}%", weekly.round()));
        }
        if windows.is_empty() {
            format!("{label} #{} (no usage reading)", self.number)
        } else {
            format!("{label} #{} ({})", self.number, windows.join(", "))
        }
    }
}

fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

fn candidate(row: &Value, now: DateTime<Utc>) -> Candidate {
    // Account-wide windows only (a model's own window and Extra usage limit part of it), and none
    // whose reset has passed: that reading is of a window that already refilled.
    let windows: Vec<&Value> = row["usage"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|window| window["model"].is_null() && window["id"] != "spend")
        .filter(|window| {
            window["resetsAt"]
                .as_str()
                .and_then(parse_time)
                .is_none_or(|at| at > now)
        })
        .collect();
    let fullest = |short: bool| {
        windows
            .iter()
            .filter(|window| (window["label"] == "5h") == short)
            .filter_map(|window| window["usedPercent"].as_f64())
            .reduce(f64::max)
    };
    Candidate {
        number: match &row["number"] {
            Value::Number(number) => number.to_string(),
            other => other.as_str().unwrap_or_default().to_string(),
        },
        short: fullest(true),
        weekly: fullest(false),
        id: agents::text(row, "id").to_string(),
    }
}

/// The most room first: the fuller of the 5h and weekly windows, then the weekly one.
fn most_room(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    a.fullest()
        .total_cmp(&b.fullest())
        .then_with(|| a.weekly.unwrap_or(0.0).total_cmp(&b.weekly.unwrap_or(0.0)))
}

/// The user's Account for new sessions rule in words, for a rule start-thread keeps (`None` for
/// Auto, Most limit remaining or unset, which pick by most room).
fn kept_rule(rule: &str) -> Option<&'static str> {
    match rule {
        "mostUsed" => Some("Most used"),
        "soonestReset" => Some("Soonest reset"),
        "lastUsed" => Some("Same as last session"),
        _ => None,
    }
}

/// The pick under the user's own rule (`name` in words): the account it picks (`rule_pick`, an
/// account id), else Ghostex's own rule decides as it would.
fn by_user_rule(
    name: &'static str,
    label: &str,
    usable: &[Candidate],
    rule_pick: Option<&str>,
) -> Choice {
    let rule_words = format!("the user's Account for new sessions rule ({name})");
    match rule_pick.and_then(|id| usable.iter().find(|account| account.id == id)) {
        Some(account) => Choice::Picked {
            number: account.number.clone(),
            why: format!("{}: {rule_words} picks it", account.words(label)),
            rule: Some(name),
        },
        None => Choice::Left {
            why: format!("{rule_words} decides"),
            rule: Some(name),
        },
    }
}

/// The account a new `provider` ("claude" or "codex") thread starts on, from an `/api/agentAccounts`
/// `roster` answer.
pub(super) fn choose(provider: &str, label: &str, roster: &Value, now: DateTime<Utc>) -> Choice {
    let rows: Vec<&Value> = roster["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["provider"] == provider && row["registered"] == true)
        .filter(|row| row["userDisabled"] != true)
        .collect();
    if rows.is_empty() {
        return Choice::Nothing;
    }
    // The accounts of the coordinator's Space (Ghostex Flow) win over every rule.
    let space = roster["accountsSpace"][provider].as_str();
    let pool_words = match space {
        Some(space) => format!("; from the accounts {space} uses"),
        None => "; from this workspace's accounts".to_string(),
    };
    // A workspace that picked its own accounts keeps the thread in that pool.
    let pool: Vec<&str> = roster["workspaceAccounts"][provider]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    // A pinned account for new sessions is the user's own pick, which a workspace's own accounts go before.
    let rule = &roster["newSessionAccounts"][provider];
    if rule["rule"] == "pinned" && space.is_none() && pool.is_empty() {
        return Choice::Left {
            why: format!(
                "the user pinned an account for new {label} sessions in Settings > Accounts, so it starts on that one"
            ),
            rule: Some("Pinned account"),
        };
    }
    // Usable: ready (signed in, not at a limit), not signed out by a session, and one Ghostex's
    // own switching may pick (never a manual-only account).
    let usable: Vec<Candidate> = rows
        .iter()
        .filter(|row| row["state"] == "ready" && row["loginExpired"] != true)
        .filter(|row| {
            row.get("autoSwitchable")
                .and_then(Value::as_bool)
                .unwrap_or(row["eligible"] == true)
        })
        .filter(|row| pool.is_empty() || pool.contains(&agents::text(row, "id")))
        .map(|row| candidate(row, now))
        .collect();
    if let Some(space) = space.filter(|_| usable.is_empty()) {
        return Choice::Left {
            why: format!(
                "none of the {label} accounts {space} uses has room now, so the thread waits for one of them and its chat asks the user what to do"
            ),
            rule: None,
        };
    }
    if usable.is_empty() {
        return Choice::Left {
            why: format!(
                "no {label} account is signed in with room it may start on (ghostex accounts), so Ghostex's Account for new sessions rule decides"
            ),
            rule: None,
        };
    }
    // Most used, Soonest reset and Same as last session are the user's explicit choice: kept. Auto, Most limit remaining or no rule: the most room.
    let rule_id = rule["rule"].as_str().unwrap_or("auto");
    if let Some(name) = kept_rule(rule_id) {
        let rule_pick = roster["defaultAccounts"][provider].as_str();
        let mut choice = by_user_rule(name, label, &usable, rule_pick);
        if let (Choice::Picked { why, .. }, false) = (&mut choice, pool.is_empty()) {
            why.push_str(&pool_words);
        }
        return choice;
    }
    let (read, unread): (Vec<&Candidate>, Vec<&Candidate>) =
        usable.iter().partition(|account| account.read());
    if read.is_empty() {
        return Choice::Left {
            why: format!(
                "no {label} account has a usage reading yet, so Ghostex's Account for new sessions rule decides"
            ),
            rule: None,
        };
    }
    let mut ranked = read;
    ranked.sort_by(|a, b| most_room(a, b).then_with(|| a.slot().cmp(&b.slot())));
    let best = ranked[0];
    let mut why = if ranked.len() == 1 && unread.is_empty() {
        format!("{}: the only {label} account with room", best.words(label))
    } else {
        format!("{}: the most room left", best.words(label))
    };
    if let Some(next) = ranked.get(1) {
        why.push_str(&format!("; next {}", next.words(label)));
    }
    if !pool.is_empty() {
        why.push_str(&pool_words);
    }
    Choice::Picked {
        number: best.number.clone(),
        why,
        rule: None,
    }
}

/// The receipt's `account` field for a choice, `None` for nothing to say.
pub(super) fn receipt(choice: &Choice) -> Option<Value> {
    let (mut out, rule) = match choice {
        Choice::Picked { number, why, rule } => {
            (json!({ "picked": format!("#{number}"), "why": why }), rule)
        }
        Choice::Left { why, rule } => (json!({ "picked": null, "why": why }), rule),
        Choice::Coordinator { number, why } => {
            (json!({ "picked": format!("#{number}"), "why": why }), &None)
        }
        Choice::Nothing => return None,
    };
    // The user's Account for new sessions rule the choice followed, in Settings' words.
    if let Some(rule) = rule {
        out["rule"] = json!(rule);
    }
    Some(out)
}
