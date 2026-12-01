//! Which saved account `ghostex coordinator start-thread` starts a Claude or Codex thread on when
//! no `--account` is given: the signed-in account of that agent with the most room left, skipping
//! accounts at or over the weekly cap (`--max-weekly`, else the user's `setup weekly-cap`).
//!
//! CDXC:Coordinators 2026-12-01 DECISION:
//! Issue #970 (@aliyy-create): a coordinator started a thread without --account and it landed on
//! Codex #4 at 22% weekly while Codex #1 sat at 0%: the Account for new sessions rule (Auto) ranks
//! by remaining room per hour to reset, from whatever reading Ghostex last kept. Users also keep
//! rules such as "every account under 85% weekly" that coordinators forget. start-thread now reads
//! the accounts fresh (a reading older than two minutes is read again), picks the usable account
//! with the most room (the fuller of its 5h and weekly windows decides, then the weekly one, then
//! the lower number), never one at or over the cap, and names the pick and why in its receipt.
//! It leaves the choice to Ghostex when the user pinned an account for new sessions in Settings,
//! when the agent runs on its own login, and when no account has a reading. A workspace's own
//! Claude accounts stay its pool. When every read account is at or over the cap it refuses, so the
//! user's rule holds; --account (an explicit pick) is never capped.
//! SEE-ALSO: server/src/accounts/default_account.rs (the Account for new sessions rule),
//! server/src/ghostex_cli/coordinator/usage_room.rs (status's Usage room, the same "usable" rule),
//! server/src/coordinators/playbook.md ("Usage room").

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use super::command::server_flags;
use crate::ghostex_cli::{
    agents,
    args::{Flags, ParsedArgs},
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

/// What start-thread does about the account.
#[derive(Debug, PartialEq)]
pub(super) enum Choice {
    /// Start on this account (`number`), for this reason.
    Picked { number: String, why: String },
    /// Leave it to Ghostex's Account for new sessions rule, saying why.
    Left { why: String },
    /// Nothing to say: the agent has no saved accounts to choose from.
    Nothing,
}

/// One candidate account as the pick weighs it.
struct Candidate {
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

/// The weekly cap a `--max-weekly` value names: a percent from 1 to 100, `off` or `0` for none.
pub(super) fn parse_cap(text: &str) -> Result<Option<f64>, String> {
    let text = text.trim().trim_end_matches('%');
    if text.eq_ignore_ascii_case("off") || text.eq_ignore_ascii_case("none") || text == "0" {
        return Ok(None);
    }
    match text.parse::<f64>() {
        Ok(percent) if percent > 0.0 && percent <= 100.0 => Ok(Some(percent)),
        _ => Err(format!(
            "A weekly cap is a percent from 1 to 100 (or off), not \"{text}\"."
        )),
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
    }
}

/// The account a new `provider` ("claude" or "codex") thread starts on, from an `/api/agentAccounts`
/// `roster` answer, honouring `cap` (a weekly percent). `Err` refuses the start: every account with
/// a reading is at or over the cap.
pub(super) fn choose(
    provider: &str,
    label: &str,
    roster: &Value,
    cap: Option<f64>,
    now: DateTime<Utc>,
) -> Result<Choice, String> {
    let rows: Vec<&Value> = roster["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["provider"] == provider && row["registered"] == true)
        .filter(|row| row["userDisabled"] != true)
        .collect();
    if rows.is_empty() {
        return Ok(Choice::Nothing);
    }
    // A pinned account for new sessions is the user's own pick.
    let rule = &roster["newSessionAccounts"][provider];
    if rule["rule"] == "pinned" {
        return Ok(Choice::Left {
            why: format!(
                "the user pinned an account for new {label} sessions in Settings > Accounts, so it starts on that one"
            ),
        });
    }
    // A workspace that picked its own Claude accounts keeps the thread in that pool.
    let pool: Vec<&str> = roster["workspaceAccounts"][provider]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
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
    if usable.is_empty() {
        return Ok(Choice::Left {
            why: format!(
                "no {label} account is signed in with room it may start on (ghostex accounts), so Ghostex's Account for new sessions rule decides"
            ),
        });
    }
    let (read, unread): (Vec<&Candidate>, Vec<&Candidate>) =
        usable.iter().partition(|account| account.read());
    if read.is_empty() {
        let capped = cap.map_or(String::new(), |cap| {
            format!(", and the {}% weekly cap could not be checked", cap.round())
        });
        return Ok(Choice::Left {
            why: format!(
                "no {label} account has a usage reading yet, so Ghostex's Account for new sessions rule decides{capped}"
            ),
        });
    }
    let (fits, over): (Vec<&Candidate>, Vec<&Candidate>) = read
        .iter()
        .partition(|account| cap.is_none_or(|cap| account.weekly.unwrap_or(0.0) < cap));
    let over_list = over
        .iter()
        .map(|account| account.words(label))
        .collect::<Vec<_>>()
        .join(", ");
    let mut ranked = fits.clone();
    ranked.sort_by(|a, b| {
        a.fullest()
            .total_cmp(&b.fullest())
            .then_with(|| a.weekly.unwrap_or(0.0).total_cmp(&b.weekly.unwrap_or(0.0)))
            .then_with(|| a.slot().cmp(&b.slot()))
    });
    let Some(best) = ranked.first() else {
        // Every account with a reading is at or over the cap.
        let cap = cap.unwrap_or(100.0);
        let unread_words = if unread.is_empty() {
            String::new()
        } else {
            format!(
                "; {} no reading, so the cap can't be checked",
                unread
                    .iter()
                    .map(|account| format!("#{}", account.number))
                    .collect::<Vec<_>>()
                    .join(", ")
                    + if unread.len() == 1 { " has" } else { " have" }
            )
        };
        return Err(format!(
            "No thread started: every {label} account with a reading is at or over the {}% weekly cap ({over_list}){unread_words}. Start it on another agent (--agent), name an account the user agreed to (--account <number>, never capped), or raise the cap for this thread (--max-weekly <percent>); the user's cap is set with ghostex coordinator setup weekly-cap.",
            cap.round()
        ));
    };
    let mut why = if ranked.len() == 1 && over.is_empty() && unread.is_empty() {
        format!("{}: the only {label} account with room", best.words(label))
    } else {
        format!("{}: the most room left", best.words(label))
    };
    if let Some(next) = ranked.get(1) {
        why.push_str(&format!("; next {}", next.words(label)));
    }
    if let (Some(cap), false) = (cap, over.is_empty()) {
        why.push_str(&format!(
            "; skipped {over_list}, at or over the {}% weekly cap",
            cap.round()
        ));
    }
    if !pool.is_empty() {
        why.push_str("; from this workspace's accounts");
    }
    Ok(Choice::Picked {
        number: best.number.clone(),
        why,
    })
}

/// The receipt's `account` field for a choice, `None` for nothing to say.
pub(super) fn receipt(choice: &Choice, cap: Option<f64>) -> Option<Value> {
    let mut out = match choice {
        Choice::Picked { number, why } => json!({ "picked": format!("#{number}"), "why": why }),
        Choice::Left { why } => json!({ "picked": null, "why": why }),
        Choice::Nothing => return None,
    };
    if let Some(cap) = cap {
        out["maxWeekly"] = json!(cap);
    }
    Some(out)
}

/// The user's weekly cap for thread accounts: `weeklyCap` in their coordinator setup default
/// (synced to their other computers with it), `None` when unset or unreadable.
pub(super) fn setup_cap(flags: &Flags) -> Option<f64> {
    read_setup_default(flags)
        .and_then(|default| default["weeklyCap"].as_f64())
        .filter(|cap| *cap > 0.0 && *cap <= 100.0)
}

fn read_setup_default(flags: &Flags) -> Option<Value> {
    call_gxserver_rpc("/api/readCoordinatorSetup", &json!({}), flags)
        .ok()
        .map(|answer| answer["default"].clone())
        .filter(Value::is_object)
}

/// `ghostex coordinator setup weekly-cap [<percent>|off] [--json]`: prints or sets the user's
/// weekly cap: start-thread then never picks an account at or over that share of its weekly
/// window. Kept in the user's coordinator setup default, so every coordinator and computer has it.
pub(super) fn weekly_cap_command(parsed: &ParsedArgs) -> CliResult<()> {
    let flags = server_flags(&parsed.flags);
    let default = read_setup_default(&flags);
    let current = default
        .as_ref()
        .and_then(|default| default["weeklyCap"].as_f64());
    let cap = match parsed.rest.first() {
        None => current,
        Some(text) => {
            let cap = parse_cap(text).map_err(CliError::Other)?;
            let mut saved = default.unwrap_or_else(|| json!({}));
            match cap {
                Some(cap) => saved["weeklyCap"] = json!(cap),
                None => {
                    if let Some(map) = saved.as_object_mut() {
                        map.remove("weeklyCap");
                    }
                }
            }
            // A default that held only the cap goes away with it.
            let saved = saved
                .as_object()
                .is_some_and(|map| !map.is_empty())
                .then_some(saved);
            call_gxserver_rpc(
                "/api/setCoordinatorSetup",
                &json!({ "default": saved }),
                &flags,
            )?;
            cap
        }
    };
    if parsed.flags.truthy("json") {
        print_json(&json!({ "weeklyCap": cap }));
        return Ok(());
    }
    match (cap, parsed.rest.is_empty()) {
        (Some(cap), true) => println!(
            "Weekly cap: {}%. start-thread never picks an account at or over it.",
            cap.round()
        ),
        (None, true) => println!(
            "No weekly cap: start-thread picks the account with the most room left, however full its week is. Set one with ghostex coordinator setup weekly-cap <percent>."
        ),
        (Some(cap), false) => println!(
            "Weekly cap set to {}%: start-thread never picks an account at or over it, on every coordinator and every computer of the user's.",
            cap.round()
        ),
        (None, false) => println!("Weekly cap turned off."),
    }
    Ok(())
}
