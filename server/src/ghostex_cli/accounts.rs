use super::{
    args::Flags,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};
use ghostex_gx_protocol::limit_resets::{self as reset_rule, ResetFit};
use serde_json::{json, Value};

const HELP: &str = "Usage: ghostex accounts [--all] [--refresh] [--json] [--server <profile>]
       ghostex accounts status [--refresh] [--json]   One line per account: its room, window reset
                                                      times, available limit resets with expiries,
                                                      and whether an agent may move a thread to it
       ghostex accounts use-reset <number|email> [--agent claude|codex] [--reset <n>] [--json]
                                                      Spend one available limit reset on a saved
                                                      Claude or Codex account (agents: only when the
                                                      user explicitly asks for it)

Lists every saved Claude (Claude Swap), Codex (Codex Swap) and Grok Build account: its number, email,
state (ready, limitReached, needsSignIn, refused when Claude refuses its plan or
organization, disabled when turned off in Settings; a ready account
with no usage reading says so, noUsageReading in --json, and may be at its limit unseen), usage
per window with reset times, available limit resets with their expiry times, which account new
sessions use (default), and its running and sleeping sessions, with a count of stopped ones (--all
lists those too). The same reading Settings > Accounts shows; --refresh reads usage again instead
of using a reading up to two minutes old. Antigravity is read about once an hour; --refresh from
an agent's session doesn't read it sooner (only the user's own Refresh does).

`accounts status` prints one line per account with its 5h/7d window reset times, any available
limit resets and when each expires (local time; a reset that only covers one model, such as
Fable, names it, with \"no help now\" while that model has room or something else ran out), and
whether an agent may switch a thread to it.
With --json, each account includes structured `windows` (with `resetsAt`) and `limitResets`
(`count` and `resets` with `id`, `expiresAt`, `helpsNow`, `clears` and, for a reset that only covers
one model, `scope` such as Fable; a reset without `scope` covers all usage). `helpsNow` is true only
when the reset clears a limit that has run out and leaves room after it. A `scope`-labeled
Claude reset like `Fable` (`clears: [\"seven_day_overage_included\"]`) only clears Fable's weekly
bucket — it does NOT reset regular weekly (`7d`) usage for Opus or Sonnet.

`accounts use-reset` spends one available limit reset (by default the soonest expiring one that
helps with what ran out; resets that only cover a model with room are left alone unless you name
one with `--reset <n>`, in `accounts status` order; name one only when the user still wants it)
and prints the outcome and updated usage reading.
Never spend a limit reset on your own; agents may run `use-reset` only when the user asks for it.
Before running `use-reset` on a `scope`-labeled reset (even when the user asks to use a reset),
check that bucket's current usage first (`ghostex accounts status` or `--json`). If that bucket
is at 0% (for example, Fable is at 0% while only regular weekly `7d` is full), do NOT spend it
silently — tell the user plainly that it only clears Fable (currently 0%) and won't give Opus
or Sonnet any room, so using it would waste the reset.

Then the accounts Ghostex reads only for their usage (Settings > Accounts): Antigravity (the
Antigravity CLI signed in on this computer, read from its own status line), Grok Build (the Grok
Build CLI signed in on this computer, read with its own sign-in), Cursor and Copilot, with
their state (ready, needsSignIn,
unavailable, disabled, loading in --json as status) and usage per window with reset times.
--json lists them under usageAccounts.

CLIProxyAPI hubs and their accounts: ghostex accounts hub --help
Use a limit reset (when asked):      ghostex accounts use-reset --help
Move a session to another account:   ghostex agents switch-account <session-ref> (--account <number|email> | --computer-login)
Restart a stuck session's agent:     ghostex agents reload <session-ref>";

const USE_RESET_HELP: &str = "Usage: ghostex accounts use-reset <number|email> [--agent claude|codex] [--reset <n>] [--json] [--server <profile>]

Spends one available limit reset on a saved Claude or Codex account and prints the outcome
(used, nothing to reset, no reset left, or failed) along with the account's updated usage reading.

Never spend a limit reset on your own: agents may run this command only when the user explicitly
asks to use a limit reset. A `scope`-labeled Claude reset like `Fable` (`clears:
[\"seven_day_overage_included\"]`) only clears Fable's weekly bucket — it does NOT reset regular
weekly (`7d`) usage for Opus or Sonnet. Before running `use-reset` on a scoped reset (even when
the user asks), check that bucket's current usage first (`ghostex accounts status` or `--json`):
if Fable is at 0% (or only regular weekly `7d` is full), do NOT spend it silently — tell the user
plainly that it only clears Fable (currently 0%) and won't give Opus or Sonnet any room, so using
it would waste the reset.

Arguments:
  <number|email>           Account number (with or without #), email, or account id
  --agent <claude|codex>   Disambiguate when both Claude and Codex have a matching account
  --reset <n>              1-based index of the reset to spend in soonest-expiry order
                           (default: the soonest expiring one that helps with what ran out;
                           one that only covers a model with room is spent only when named here)
  --json                   Print structured JSON output
  --server <profile>       Target a named gxserver profile";

/// `ghostex accounts`: the `/api/agentAccounts` `roster` (server/src/accounts/cli.rs).
pub(crate) fn run(args: &[String]) -> CliResult<()> {
    if args.first().map(String::as_str) == Some("hub") {
        return super::accounts_hub::run(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("use-reset") {
        return run_use_reset(&args[1..]);
    }
    let status = args.first().map(String::as_str) == Some("status");
    let args = if status { &args[1..] } else { args };
    let mut json_output = false;
    let mut refresh = false;
    let mut all_sessions = false;
    let mut flags = Flags::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "--json" => json_output = true,
            "--refresh" => refresh = true,
            "--all" => all_sessions = true,
            "--server" => {
                let profile = rest
                    .next()
                    .filter(|value| !value.starts_with("--"))
                    .ok_or_else(|| CliError::Other("--server requires a value.".into()))?;
                flags.insert_text("server", profile);
            }
            other => {
                return Err(CliError::Other(format!(
                    "Unknown argument: {other}. See ghostex accounts --help."
                )))
            }
        }
    }
    // Reading usage asks every account's provider; give it longer than the usual 15 seconds.
    flags.insert_text("timeout", "90000");
    let roster = call_gxserver_rpc(
        "/api/agentAccounts",
        &json!({ "operation": "roster", "refresh": refresh, "allSessions": all_sessions }),
        &flags,
    )?;
    if status {
        return print_status(&roster, json_output, refresh);
    }
    if json_output {
        print_json(&json!({
            "ok": true,
            "accounts": roster["accounts"],
            "usageAccounts": roster["usageAccounts"],
            "helpers": roster["helpers"],
        }));
        return Ok(());
    }
    let rows = roster["accounts"].as_array().cloned().unwrap_or_default();
    let usage_rows = roster["usageAccounts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if rows.is_empty() && usage_rows.is_empty() {
        println!("No accounts are saved. Add one in Settings > Accounts.");
    }
    for provider in ["claude", "codex", "grok"] {
        let accounts: Vec<&Value> = rows
            .iter()
            .filter(|row| row["provider"] == provider)
            .collect();
        if accounts.is_empty() {
            continue;
        }
        println!(
            "{}",
            match provider {
                "claude" => "CLAUDE",
                "grok" => "GROK BUILD",
                _ => "CODEX",
            }
        );
        for row in accounts {
            print_account(row, all_sessions);
        }
        println!();
    }
    // CDXC:Coordinators 2026-11-22 DECISION:
    // A coordinator asked to move work off a Claude pool that is out needs to see which other
    // agents have room. Antigravity's is what the Antigravity CLI's status line reports on this computer; these
    // accounts have no number (they never run or switch a session).
    for (provider, heading) in [
        ("antigravity", "ANTIGRAVITY (from the Antigravity CLI)"),
        ("grok", "GROK BUILD (from the Grok Build CLI)"),
        ("cursor", "CURSOR"),
        ("copilot", "COPILOT"),
    ] {
        let accounts: Vec<&Value> = usage_rows
            .iter()
            .filter(|row| row["provider"] == provider)
            .collect();
        if accounts.is_empty() {
            continue;
        }
        println!("{heading}");
        for row in accounts {
            print_usage_account(row);
        }
        println!();
    }
    Ok(())
}

/// An Antigravity, Cursor or Copilot account (`usageAccounts`, server/src/accounts/usage_only/).
fn print_usage_account(row: &Value) {
    let text = |key: &str| row[key].as_str().unwrap_or_default();
    let label = if text("email").is_empty() {
        text("name")
    } else {
        text("email")
    };
    let mut marks = vec![match text("status") {
        "loginRequired" => "needs sign-in".to_string(),
        "loading" => "no usage reading yet".to_string(),
        other => other.to_string(),
    }];
    if !text("plan").is_empty() {
        marks.push(format!("plan {}", text("plan")));
    }
    println!("  {:<40} {}", label, marks.join(", "));
    let usage = usage_text(row);
    if !usage.is_empty() {
        let stale = if row["usageStale"] == true {
            " [last known]"
        } else {
            ""
        };
        println!("        {usage}{stale}");
    }
    let details: Vec<String> = row["details"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|detail| {
            format!(
                "{} {}",
                detail["label"].as_str().unwrap_or_default(),
                detail["value"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if !details.is_empty() {
        println!("        {}", details.join(" · "));
    }
    if let Some(error) = row["usageError"].as_str().filter(|error| !error.is_empty()) {
        println!("        {error}");
    }
    if let Some(error) = row["refreshError"]
        .as_str()
        .filter(|error| !error.is_empty())
    {
        println!("        Refresh: {error}");
    }
}

/// "5h 12% (resets Nov 22 09:00) · 7d 4% (resets Nov 27 10:00)" for a row's `usage`.
fn usage_text(row: &Value) -> String {
    row["usage"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|window| {
            let percent = window["usedPercent"].as_f64().unwrap_or(0.0).round();
            let mut part = format!(
                "{} {percent}%",
                window["label"].as_str().unwrap_or_default()
            );
            if let Some(at) = window["resetsAt"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            {
                part.push_str(&format!(
                    " (resets {})",
                    crate::clock_text::moment(&at.with_timezone(&chrono::Local), "%b %-d {time}")
                ));
            }
            part
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// "Sign-in ends Jan 21 9:00 AM", with what to do in its last week.
fn sign_in_ends_line(row: &Value) -> Option<String> {
    let ends = chrono::DateTime::parse_from_rfc3339(row["signInEndsAt"].as_str()?).ok()?;
    let day = crate::clock_text::moment(&ends.with_timezone(&chrono::Local), "%b %-d {time}");
    Some(if row["signInEndsSoon"] == true {
        format!("Sign-in ends {day}: sign in again in Settings > Accounts before then")
    } else {
        format!("Sign-in ends {day}")
    })
}

fn print_account(row: &Value, all_sessions: bool) {
    let text = |key: &str| row[key].as_str().unwrap_or_default();
    let label = if text("email").is_empty() {
        text("name")
    } else {
        text("email")
    };
    let mut marks = vec![match text("state") {
        "ready" if row["noUsageReading"] == true => "ready, no usage reading".to_string(),
        "ready" => "ready".to_string(),
        "limitReached" => "limit reached".to_string(),
        "needsSignIn" => "needs sign-in".to_string(),
        "refused" => "refused by Claude".to_string(),
        other => other.to_string(),
    }];
    if row["default"] == true {
        marks.push("default".into());
    }
    if row["registered"] != true {
        marks.push("not added in Settings".into());
    } else if row["eligible"] != true {
        marks.push("manual only".into());
    }
    println!(
        "  #{:<3} {:<36} {}",
        text("number"),
        label,
        marks.join(", ")
    );
    let usage = usage_text(row);
    if !usage.is_empty() {
        let stale = if row["usageStale"] == true {
            " [last known]"
        } else {
            ""
        };
        println!("        {usage}{stale}");
    }
    if let Some(error) = row["usageError"].as_str().filter(|error| !error.is_empty()) {
        println!("        {error}");
    }
    if let Some(error) = row["refreshError"]
        .as_str()
        .filter(|error| !error.is_empty())
    {
        println!("        Refresh: {error}");
    }
    if let Some(reason) = row["disabledReason"].as_str() {
        println!("        {reason}");
    }
    if let Some(line) = sign_in_ends_line(row) {
        println!("        {line}");
    }
    if let Some(line) = resets_line(row) {
        println!("        {line}");
    }
    let sessions = row["sessions"].as_array().cloned().unwrap_or_default();
    if !sessions.is_empty() {
        println!("        Sessions ({}):", sessions.len());
        for session in sessions {
            println!(
                "          {}  {}  {}",
                session["globalRef"].as_str().unwrap_or_default(),
                session["lifecycleState"].as_str().unwrap_or_default(),
                session["title"]
                    .as_str()
                    .unwrap_or_default()
                    .replace(['\n', '\r', '\t'], " ")
            );
        }
    }
    let stopped = row["stoppedSessionCount"].as_u64().unwrap_or(0);
    if stopped > 0 && !all_sessions {
        println!("        + {stopped} stopped (ghostex accounts --all lists them)");
    }
}

/// CDXC:AgentProviders 2026-11-21 DECISION:
/// User: "why can't u see that they have resets btw?" The JSON always carried `resetCredits` (Claude's from Anthropic's reset grants, claude_resets.rs; Codex's reset credits), but the text listing never printed it, so an account at its limit looked the same with or without a reset to free it. Each account that reports resets now says how many are left and when the soonest one expires; an account whose plan has no reset program prints nothing.
fn resets_line(row: &Value) -> Option<String> {
    if let Some(error) = row["resetCreditsError"]
        .as_str()
        .filter(|error| !error.is_empty())
    {
        return Some(format!("Limit resets: {error}"));
    }
    let count = row["resetCredits"].as_u64()?;
    if count == 0 {
        return Some("Limit resets: none left".into());
    }
    let details = row["resetCreditDetails"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let soonest = details
        .iter()
        .filter_map(|credit| credit["expiresAt"].as_str())
        .filter_map(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .min();
    let mut scopes = std::collections::BTreeMap::<String, usize>::new();
    for scope in details.iter().filter_map(reset_scope) {
        *scopes.entry(scope).or_default() += 1;
    }
    let mut notes: Vec<String> = scopes
        .into_iter()
        .map(|(scope, n)| {
            if n as u64 == count {
                scope
            } else {
                format!("{n} {scope}")
            }
        })
        .collect();
    if let Some(at) = soonest {
        notes.push(format!(
            "soonest expires {}",
            crate::clock_text::moment(&at.with_timezone(&chrono::Local), "%b %-d {time}")
        ));
    }
    if reset_rule::only_idle_resets(row) {
        notes.push("no help now".into());
    }
    let mut line = format!("Limit resets: {count} left");
    if !notes.is_empty() {
        line.push_str(&format!(" ({})", notes.join("; ")));
    }
    Some(line)
}

/// The model a reset is limited to ("Fable"), as gxserver labels it (accounts/claude_resets.rs
/// `scope`); `None` for a reset that covers all usage.
fn reset_scope(credit: &Value) -> Option<String> {
    reset_rule::scope(credit).map(str::to_string)
}

/// CDXC:Coordinators 2026-11-22 DECISION:
/// User (context-bloat page, fix 4): `ghostex accounts` printed 312 lines, 307 of them the
/// sessions on each account, when a coordinator needs five: which account it may move a thread
/// to. `accounts status` prints one line per account with its room, window reset times, available
/// limit resets with each expiry, and that answer, from the roster's `autoSwitchable` (Ghostex's
/// own automatic switching rule, `SavedAccount::auto_switchable`): manual only is the user's to
/// name, turned off or signed out is never.
/// CDXC:AgentProviders 2026-12-05 DECISION:
/// User: "Add the command to do this then use it :) I'm not on my pc. I want this command in the
/// app for agents to be able to reset for claude and Codex when user asks for it". `accounts
/// use-reset` spends one available reset when the user explicitly asks; agents never spend one on
/// their own.
/// SEE-ALSO: server/src/accounts/cli.rs (`roster`, `resolve_ready_account`),
/// server/src/ghostex_cli/coordinator/usage_room.rs, server/src/coordinators/playbook_chapters.md.
fn print_status(roster: &Value, json_output: bool, refresh: bool) -> CliResult<()> {
    let rows = roster["accounts"].as_array().cloned().unwrap_or_default();
    let usage_rows = roster["usageAccounts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let now = chrono::Utc::now();
    let verdict = |row: &Value| -> (&'static str, String, String) {
        let text = |key: &str| row[key].as_str().unwrap_or_default();
        let limited = row["limitReached"]
            .as_array()
            .is_some_and(|windows| !windows.is_empty());
        let frees = row["usage"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|window| window["usedPercent"].as_f64().unwrap_or(0.0) >= 100.0)
            .filter_map(|window| window["resetsAt"].as_str())
            .filter_map(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .filter(|at| *at > now)
            .max()
            .map(|at| {
                crate::clock_text::moment(&at.with_timezone(&chrono::Local), "%b %-d {time}")
            });
        let automatic = row
            .get("autoSwitchable")
            .and_then(Value::as_bool)
            .unwrap_or(row["eligible"] == true);
        let manual = row["registered"] == true && row["eligible"] != true;
        if row["userDisabled"] == true || text("status") == "disabled" {
            return ("off", "turned off in Settings".into(), "no".into());
        }
        if row["registered"] != true {
            return (
                "new",
                "not added in Settings".into(),
                "no (not added in Settings)".into(),
            );
        }
        if text("state") == "needsSignIn" || row["loginExpired"] == true {
            return (
                "sign-in",
                "needs signing in".into(),
                "no, the user must sign in".into(),
            );
        }
        if let Some(reason) = row["disabledReason"].as_str() {
            return (
                "refused",
                reason.trim_end_matches('.').to_string(),
                "no, until the user reconnects it".into(),
            );
        }
        let room = account_windows_text(row);
        if limited {
            let room = if !room.is_empty() {
                room
            } else {
                let at = frees.unwrap_or_default();
                format!(
                    "{}{}",
                    row["limitReached"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|window| format!("{window} 100%"))
                        .collect::<Vec<_>>()
                        .join(" · "),
                    if at.is_empty() {
                        String::new()
                    } else {
                        format!(", frees {at}")
                    }
                )
            };
            return (
                "limit",
                room,
                if manual {
                    "no (manual only, at its limit)".into()
                } else {
                    "no, until then".into()
                },
            );
        }
        let room = if row["noUsageReading"] == true {
            "no usage reading".to_string()
        } else if row["usageStale"] == true && !room.is_empty() {
            format!("{room} [old]")
        } else {
            room
        };
        if manual || !automatic {
            return (
                "ready",
                room,
                "only if the user names it (manual only)".into(),
            );
        }
        let mut answer = "yes".to_string();
        if row["noUsageReading"] == true {
            answer.push_str(", but check its room first");
        }
        if row["default"] == true {
            answer.push_str(", default");
        }
        ("ready", room, answer)
    };
    if json_output {
        let accounts: Vec<Value> = rows
            .iter()
            .map(|row| {
                let (state, room, answer) = verdict(row);
                let windows = account_windows_json(row);
                let resets = limit_resets(row, now).to_json();
                let mut entry = json!({
                    "id": row["id"],
                    "provider": row["provider"],
                    "number": row["number"],
                    "email": row["email"],
                    "default": row["default"] == true,
                    "state": state,
                    "room": room,
                    "windows": windows,
                    "limitResets": resets,
                    "maySwitch": answer.starts_with("yes"),
                    "manualOnly": row["registered"] == true && row["eligible"] != true,
                    "usageStale": row["usageStale"] == true,
                    "usageUpdatedAt": row["usageUpdatedAt"],
                    "answer": answer,
                });
                if let Some(error) = row["usageError"].as_str().filter(|e| !e.is_empty()) {
                    entry["usageError"] = json!(error);
                }
                if let Some(error) = row["refreshError"].as_str().filter(|e| !e.is_empty()) {
                    entry["refreshError"] = json!(error);
                }
                entry
            })
            .collect();
        let usage: Vec<Value> = usage_rows
            .iter()
            .map(|row| {
                let windows = account_windows_json(row);
                let mut entry = json!({
                    "provider": row["provider"],
                    "email": row["email"],
                    "status": row["status"],
                    "room": format_windows_json(&windows),
                    "windows": windows,
                    "usageStale": row["usageStale"] == true,
                    "usageUpdatedAt": row["usageUpdatedAt"],
                });
                if let Some(error) = row["usageError"].as_str().filter(|e| !e.is_empty()) {
                    entry["usageError"] = json!(error);
                }
                if let Some(error) = row["refreshError"].as_str().filter(|e| !e.is_empty()) {
                    entry["refreshError"] = json!(error);
                }
                entry
            })
            .collect();
        print_json(&json!({ "ok": true, "accounts": accounts, "usageAccounts": usage }));
        return Ok(());
    }
    if rows.is_empty() && usage_rows.is_empty() {
        println!("No accounts are saved. Add one in Settings > Accounts.");
        return Ok(());
    }
    for (provider, heading) in [
        ("claude", "Claude"),
        ("codex", "Codex"),
        ("grok", "Grok Build"),
    ] {
        let accounts: Vec<&Value> = rows
            .iter()
            .filter(|row| row["provider"] == provider)
            .collect();
        if accounts.is_empty() {
            continue;
        }
        let lines: Vec<(&Value, (&'static str, String, String))> =
            accounts.iter().map(|row| (*row, verdict(row))).collect();
        let default = accounts
            .iter()
            .find(|row| row["default"] == true)
            .map(|row| format!("#{}", row["number"].as_str().unwrap_or_default()));
        let may: Vec<String> = lines
            .iter()
            .filter(|(_, (_, _, answer))| answer.starts_with("yes"))
            .map(|(row, _)| format!("#{}", row["number"].as_str().unwrap_or_default()))
            .collect();
        println!(
            "{heading}  ({}you may switch a thread to: {})",
            default
                .map(|number| format!("new threads use {number}; "))
                .unwrap_or_default(),
            if may.is_empty() {
                "none, ask the user".to_string()
            } else {
                may.join(", ")
            }
        );
        let email_width = lines
            .iter()
            .map(|(row, _)| label(row).chars().count())
            .max()
            .unwrap_or(0);
        for (row, (state, room, answer)) in &lines {
            let resets = limit_resets(row, now).text();
            let detail = match (room.is_empty(), resets) {
                (true, Some(resets)) => resets,
                (false, Some(resets)) => format!("{room} · {resets}"),
                (false, None) => room.clone(),
                (true, None) => String::new(),
            };
            if detail.is_empty() {
                println!(
                    "  #{:<2} {:<email_width$}  {:<7}  {answer}",
                    row["number"].as_str().unwrap_or_default(),
                    label(row),
                    state,
                );
            } else {
                println!(
                    "  #{:<2} {:<email_width$}  {:<7}  {detail}  {answer}",
                    row["number"].as_str().unwrap_or_default(),
                    label(row),
                    state,
                );
            }
            let refresh_note = row["refreshError"]
                .as_str()
                .filter(|e| !e.is_empty())
                .or_else(|| {
                    refresh
                        .then(|| row["usageError"].as_str().filter(|e| !e.is_empty()))
                        .flatten()
                });
            if let Some(note) = refresh_note {
                println!("        Refresh: {note}");
            }
        }
    }
    for (provider, heading) in [
        ("antigravity", "Antigravity"),
        ("grok", "Grok Build"),
        ("cursor", "Cursor"),
        ("copilot", "Copilot"),
    ] {
        for row in usage_rows.iter().filter(|row| row["provider"] == provider) {
            let status = match row["status"].as_str().unwrap_or_default() {
                "loginRequired" => "needs sign-in",
                "loading" => "no reading yet",
                other => other,
            };
            let room = account_windows_text(row);
            let room = if row["usageStale"] == true && !room.is_empty() {
                format!("{room} [old]")
            } else {
                room
            };
            if room.is_empty() {
                println!("{heading:<21} {}  {status}", label(row));
            } else {
                println!("{heading:<21} {}  {status}  {room}", label(row));
            }
            let refresh_note = row["refreshError"]
                .as_str()
                .filter(|e| !e.is_empty())
                .or_else(|| {
                    refresh
                        .then(|| row["usageError"].as_str().filter(|e| !e.is_empty()))
                        .flatten()
                });
            if let Some(note) = refresh_note {
                println!("        Refresh: {note}");
            }
        }
    }
    println!(
        "Sessions per account: ghostex accounts. Limit resets: never spend one on your own; only run ghostex accounts use-reset when the user asks."
    );
    Ok(())
}

fn label(row: &Value) -> &str {
    match row["email"].as_str().unwrap_or_default() {
        "" => row["name"].as_str().unwrap_or_default(),
        email => email,
    }
}

/// One available limit reset as reported by `accounts status` and `coordinator status usage`.
pub(crate) struct LimitResetItem {
    pub(crate) id: Option<String>,
    pub(crate) expires_at: Option<String>,
    pub(crate) note: Option<String>,
    /// "Fable" for a reset that only covers Fable; `None` for one that covers all usage.
    pub(crate) scope: Option<String>,
    /// The limits it clears, in Anthropic's names, when the computer says.
    pub(crate) clears: Option<Vec<String>>,
    /// What it does for the account now.
    pub(crate) fit: ResetFit,
}

impl LimitResetItem {
    fn is_paused(&self) -> bool {
        self.note
            .as_deref()
            .is_some_and(|note| note.to_ascii_lowercase().contains("paused"))
    }
}

/// Summary of an account's available limit resets.
pub(crate) struct LimitResetSummary {
    pub(crate) count: u64,
    pub(crate) resets: Vec<LimitResetItem>,
    pub(crate) error: Option<String>,
    /// One of the account's limits is used up.
    ran_out: bool,
}

impl LimitResetSummary {
    pub(crate) fn to_json(&self) -> Value {
        let resets: Vec<Value> = self
            .resets
            .iter()
            .map(|item| {
                let mut entry = json!({
                    "expiresAt": item.expires_at,
                    "helpsNow": item.fit == ResetFit::Helps,
                });
                if let Some(id) = &item.id {
                    entry["id"] = json!(id);
                }
                if let Some(note) = &item.note {
                    entry["note"] = json!(note);
                }
                if let Some(scope) = &item.scope {
                    entry["scope"] = json!(scope);
                }
                if let Some(clears) = &item.clears {
                    entry["clears"] = json!(clears);
                }
                entry
            })
            .collect();
        let mut out = json!({
            "count": self.count,
            "resets": resets,
        });
        if let Some(error) = &self.error {
            out["error"] = json!(error);
        }
        out
    }

    pub(crate) fn text(&self) -> Option<String> {
        format_limit_resets_json(&self.to_json())
    }

    /// The reset `use-reset` spends when none is named, with its number: the soonest expiring one
    /// that helps with what ran out; else the soonest for all usage, but only while nothing ran
    /// out or its computer doesn't say what it clears. `None`: spending one is the user's call.
    fn pick(&self) -> Option<(usize, &LimitResetItem)> {
        let first = |wanted: &dyn Fn(&LimitResetItem) -> bool| {
            self.resets
                .iter()
                .enumerate()
                .find(|(_, item)| wanted(item))
                .map(|(index, item)| (index + 1, item))
        };
        let usable = |item: &LimitResetItem| item.id.is_some() && !item.is_paused();
        let general = |item: &LimitResetItem| {
            item.scope.is_none() && (!self.ran_out || item.fit == ResetFit::Unknown)
        };
        first(&|item| usable(item) && item.fit == ResetFit::Helps)
            .or_else(|| first(&|item| usable(item) && general(item)))
            .or_else(|| first(&|item| item.id.is_some() && general(item)))
            .or_else(|| first(&general))
    }

    /// Why [`Self::pick`] named none.
    fn why_none(&self, row: &Value) -> String {
        if self
            .resets
            .iter()
            .any(|item| item.is_paused() && item.fit == ResetFit::Helps)
        {
            return "The reset that would help is paused by Anthropic for now.".into();
        }
        let credits = row["resetCreditDetails"].as_array();
        credits
            .filter(|credits| reset_rule::all_for(credits).is_some())
            .and_then(|credits| reset_rule::only_resets_line(row, &credits[0]))
            .unwrap_or_else(|| "No reset it has clears the limit that ran out.".into())
    }
}

/// Reads an account's unexpired limit resets, soonest expiry first.
pub(crate) fn limit_resets(row: &Value, now: chrono::DateTime<chrono::Utc>) -> LimitResetSummary {
    let error = row["resetCreditsError"]
        .as_str()
        .filter(|error| !error.is_empty())
        .map(str::to_string);
    if let Some(details) = row["resetCreditDetails"].as_array() {
        let mut items: Vec<(Option<chrono::DateTime<chrono::Utc>>, LimitResetItem)> = Vec::new();
        for credit in details {
            let id = credit["id"]
                .as_str()
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let expires_at = credit["expiresAt"]
                .as_str()
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let parsed = expires_at
                .as_deref()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .map(|at| at.with_timezone(&chrono::Utc));
            if parsed.is_some_and(|at| at <= now) {
                continue;
            }
            let note = credit["note"]
                .as_str()
                .filter(|note| !note.is_empty())
                .map(str::to_string);
            let scope = reset_scope(credit);
            let clears = credit["clears"].as_array().map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
            items.push((
                parsed,
                LimitResetItem {
                    id,
                    expires_at,
                    note,
                    scope,
                    clears,
                    fit: reset_rule::fit_of(row, credit),
                },
            ));
        }
        items.sort_by(|a, b| match (a.0, b.0) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
        let resets: Vec<LimitResetItem> = items.into_iter().map(|(_, item)| item).collect();
        return LimitResetSummary {
            count: resets.len() as u64,
            resets,
            error,
            ran_out: reset_rule::ran_out(row),
        };
    }
    let count = row["resetCredits"].as_u64().unwrap_or(0);
    LimitResetSummary {
        count,
        resets: Vec::new(),
        error,
        ran_out: reset_rule::ran_out(row),
    }
}

/// Formats structured `limitResets` JSON into e.g. `"2 resets (expire Nov 24 18:00, Dec 1 09:00)"`.
pub(crate) fn format_limit_resets_json(value: &Value) -> Option<String> {
    let count = value["count"].as_u64().unwrap_or(0);
    if count == 0 {
        return None;
    }
    let noun = if count == 1 {
        "1 reset".to_string()
    } else {
        format!("{count} resets")
    };
    let verb = if count == 1 { "expires" } else { "expire" };
    let resets = value["resets"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    // "2 resets for Fable, no help now (expire ...)": all of them are for one model.
    let model = reset_rule::all_for(resets);
    let noun = match model {
        Some(model) if resets.iter().any(|reset| reset["helpsNow"] == true) => {
            format!("{noun} for {model}")
        }
        Some(model) => format!("{noun} for {model}, no help now"),
        None => noun,
    };
    if resets.is_empty() {
        return Some(format!("{noun} (expiry unavailable)"));
    }
    let mut any_expiry = false;
    let mut any_paused = false;
    let mut any_scoped = false;
    let mut parts = Vec::with_capacity(resets.len());
    for reset in resets {
        let paused = reset["note"]
            .as_str()
            .is_some_and(|note| note.to_ascii_lowercase().contains("paused"));
        any_paused |= paused;
        let scope = reset_rule::scope(reset).filter(|_| model.is_none());
        let local = reset["expiresAt"]
            .as_str()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| {
                crate::clock_text::moment(&at.with_timezone(&chrono::Local), "%b %-d {time}")
            });
        any_expiry |= local.is_some();
        let mut part = local.unwrap_or_else(|| "no expiry".to_string());
        if let Some(scope) = scope {
            part.push_str(&format!(", {scope}"));
        }
        if paused {
            part.push_str(", paused");
        }
        any_scoped |= scope.is_some();
        parts.push(part);
    }
    if !any_expiry && !any_paused && !any_scoped {
        return Some(format!("{noun} (no expiry)"));
    }
    Some(format!("{noun} ({verb} {})", parts.join(", ")))
}

/// Account-wide usage windows (excluding model-scoped windows and Extra usage), with `resetsAt`.
pub(crate) fn account_windows_json(row: &Value) -> Vec<Value> {
    row["usage"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|window| window["model"].is_null() && window["id"] != "spend")
        .map(|window| {
            json!({
                "label": window["label"].as_str().unwrap_or_default(),
                "usedPercent": window["usedPercent"],
                "resetsAt": window["resetsAt"],
            })
        })
        .collect()
}

/// `"5h 98% (resets Nov 22 15:00) · 7d 19% (resets Nov 27 10:00)"` from structured `windows` JSON.
pub(crate) fn format_windows_json(windows: &[Value]) -> String {
    windows
        .iter()
        .map(|window| {
            let mut part = format!(
                "{} {}%",
                window["label"].as_str().unwrap_or_default(),
                window["usedPercent"].as_f64().unwrap_or(0.0).round()
            );
            if let Some(at) = window["resetsAt"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            {
                part.push_str(&format!(
                    " (resets {})",
                    crate::clock_text::moment(&at.with_timezone(&chrono::Local), "%b %-d {time}")
                ));
            }
            part
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Account-wide windows with each window's local reset time.
pub(crate) fn account_windows_text(row: &Value) -> String {
    format_windows_json(&account_windows_json(row))
}

/// CDXC:AgentProviders 2026-12-05 DECISION:
/// User (2026-12-05): "Add the command to do this then use it :) I'm not on my pc. I want this
/// command in the app for agents to be able to reset for claude and Codex when user asks for it".
/// `ghostex accounts use-reset` spends one available limit reset on a saved Claude or Codex
/// account through the same `/api/agentAccounts` `redeemReset` operation the Usage panel's Use
/// button calls (server/src/accounts/reset_claim.rs), defaulting to the soonest-expiring reset
/// (or `--reset <n>` in `accounts status` order), then reads and prints the account's new usage
/// reading. Agents must only run it when the user explicitly asks for it.
fn run_use_reset(args: &[String]) -> CliResult<()> {
    let mut account_arg: Option<String> = None;
    let mut agent_filter: Option<&'static str> = None;
    let mut reset_index: Option<usize> = None;
    let mut json_output = false;
    let mut flags = Flags::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USE_RESET_HELP}");
                return Ok(());
            }
            "--json" => json_output = true,
            "--agent" => {
                let value = rest
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| CliError::Other("--agent requires claude or codex.".into()))?;
                agent_filter = Some(parse_agent_filter(value)?);
            }
            "--reset" => {
                let value = rest
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| CliError::Other("--reset requires a positive number.".into()))?;
                reset_index = Some(parse_reset_index(value)?);
            }
            "--server" => {
                let profile = rest
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| CliError::Other("--server requires a value.".into()))?;
                flags.insert_text("server", profile);
            }
            other if other.starts_with("--agent=") => {
                agent_filter = Some(parse_agent_filter(&other["--agent=".len()..])?);
            }
            other if other.starts_with("--reset=") => {
                reset_index = Some(parse_reset_index(&other["--reset=".len()..])?);
            }
            other if other.starts_with("--server=") => {
                let profile = &other["--server=".len()..];
                if profile.is_empty() {
                    return Err(CliError::Other("--server requires a value.".into()));
                }
                flags.insert_text("server", profile);
            }
            other if other.starts_with('-') => {
                return Err(CliError::Other(format!(
                    "Unknown argument: {other}. See ghostex accounts use-reset --help."
                )));
            }
            positional => {
                if account_arg.is_some() {
                    return Err(CliError::Other(format!(
                        "Unexpected argument: {positional}. See ghostex accounts use-reset --help."
                    )));
                }
                account_arg = Some(positional.to_string());
            }
        }
    }
    let wanted = account_arg
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            CliError::Other(
                "Account number or email is required. See ghostex accounts use-reset --help."
                    .into(),
            )
        })?;

    // Refresh account usage and reset credits before picking a reset to spend.
    flags.insert_text("timeout", "90000");
    let roster = call_gxserver_rpc(
        "/api/agentAccounts",
        &json!({ "operation": "roster", "refresh": true, "allSessions": false }),
        &flags,
    )?;
    let rows = roster["accounts"].as_array().cloned().unwrap_or_default();
    let row = resolve_reset_account(&rows, wanted, agent_filter)?;
    let account_name = format_account_name(row);

    if row["registered"] != true {
        return Err(CliError::Other(format!(
            "{account_name} is not added in Settings > Accounts. Add it there before using a reset."
        )));
    }
    if row["userDisabled"] == true || row["status"] == "disabled" {
        return Err(CliError::Other(format!(
            "{account_name} is turned off in Settings > Accounts. Turn it on there before using a reset."
        )));
    }
    if row["state"] == "needsSignIn" || row["status"] != "ready" {
        return Err(CliError::Other(format!(
            "{account_name} needs to be signed in on this computer before using a reset."
        )));
    }

    let now = chrono::Utc::now();
    let summary = limit_resets(row, now);
    if summary.resets.is_empty() {
        let (outcome, message) = if let Some(error) = summary.error {
            ("failed", error)
        } else if summary.count > 0 {
            (
                "failed",
                "Reset details are unavailable. Refresh usage and try again.".to_string(),
            )
        } else {
            (
                "noCredit",
                format!("{account_name} has no available limit resets."),
            )
        };
        finish_use_reset(outcome, &message, row, None, json_output);
        return Ok(());
    }

    let (chosen_number, chosen_reset) = match reset_index {
        Some(n) => {
            let Some(item) = summary.resets.get(n - 1) else {
                return Err(CliError::Other(format!(
                    "{account_name} has {} available limit reset{}; --reset {n} is out of range.",
                    summary.resets.len(),
                    if summary.resets.len() == 1 { "" } else { "s" }
                )));
            };
            (n, item)
        }
        None => match summary.pick() {
            Some(picked) => picked,
            None => {
                finish_use_reset(
                    "nothingToReset",
                    &format!(
                        "{} Nothing was used. Tell the user; only if they still want it, name it with --reset <n>.",
                        summary.why_none(row)
                    ),
                    row,
                    None,
                    json_output,
                );
                return Ok(());
            }
        },
    };

    let Some(credit_id) = chosen_reset.id.as_deref() else {
        finish_use_reset(
            "failed",
            "Reset identifier is unavailable. Refresh usage and try again.",
            row,
            None,
            json_output,
        );
        return Ok(());
    };
    let account_id = row["id"].as_str().unwrap_or_default();
    if account_id.is_empty() {
        return Err(CliError::Other(format!(
            "{account_name} has no account identifier."
        )));
    }

    let mut chosen_meta = json!({
        "index": chosen_number,
        "id": credit_id,
        "expiresAt": chosen_reset.expires_at,
    });
    if let Some(scope) = &chosen_reset.scope {
        chosen_meta["scope"] = json!(scope);
    }
    let request_id = format!("cli-{}", uuid::Uuid::new_v4());
    // Claiming may wait up to 40s for a post-claim Claude usage screen read plus provider network
    // latency, so give the RPC 120 seconds.
    flags.insert_text("timeout", "120000");
    let (outcome, message) = match call_gxserver_rpc(
        "/api/agentAccounts",
        &json!({
            "operation": "redeemReset",
            "id": account_id,
            "creditId": credit_id,
            "requestId": request_id,
        }),
        &flags,
    ) {
        Ok(answer) => (
            answer["outcome"].as_str().unwrap_or("failed").to_string(),
            answer["message"].as_str().unwrap_or_default().to_string(),
        ),
        Err(CliError::Rpc { message, .. }) => ("failed".to_string(), message),
        Err(error) => return Err(error),
    };

    // `redeemReset` refreshes account usage before returning, so reading the cached roster
    // picks up the new reading immediately without polling every other account again.
    flags.insert_text("timeout", "30000");
    let updated_row = call_gxserver_rpc(
        "/api/agentAccounts",
        &json!({ "operation": "roster", "cachedOnly": true, "allSessions": false }),
        &flags,
    )
    .ok()
    .and_then(|after| {
        after["accounts"]
            .as_array()
            .and_then(|accounts| {
                accounts
                    .iter()
                    .find(|a| a["id"].as_str() == Some(account_id))
            })
            .cloned()
    });
    let after = updated_row.as_ref().unwrap_or(row);
    finish_use_reset(&outcome, &message, after, Some(chosen_meta), json_output);
    Ok(())
}

fn parse_agent_filter(value: &str) -> CliResult<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "claude" => Ok("claude"),
        "codex" => Ok("codex"),
        _ => Err(CliError::Other("--agent must be claude or codex.".into())),
    }
}

fn parse_reset_index(value: &str) -> CliResult<usize> {
    let parsed = value.trim().parse::<usize>().map_err(|_| {
        CliError::Other("--reset must be a positive number (1 is the soonest expiring).".into())
    })?;
    if parsed == 0 {
        return Err(CliError::Other(
            "--reset must be a positive number (1 is the soonest expiring).".into(),
        ));
    }
    Ok(parsed)
}

fn provider_title(provider: &str) -> &str {
    match provider {
        "claude" => "Claude",
        "codex" => "Codex",
        other => other,
    }
}

fn format_account_name(row: &Value) -> String {
    let provider = provider_title(row["provider"].as_str().unwrap_or_default());
    let number = row["number"].as_str().unwrap_or_default();
    let display = label(row);
    match (number.is_empty(), display.is_empty()) {
        (false, false) => format!("{provider} #{number} ({display})"),
        (false, true) => format!("{provider} #{number}"),
        (true, false) => format!("{provider} ({display})"),
        (true, true) => provider.to_string(),
    }
}

fn resolve_reset_account<'a>(
    rows: &'a [Value],
    wanted: &str,
    agent_filter: Option<&str>,
) -> CliResult<&'a Value> {
    let wanted_number = wanted.strip_prefix('#').unwrap_or(wanted);
    let scoped: Vec<&Value> = rows
        .iter()
        .filter(|row| agent_filter.is_none_or(|agent| row["provider"].as_str() == Some(agent)))
        .collect();
    let matches_row = |row: &&Value| -> bool {
        row["id"].as_str() == Some(wanted)
            || row["number"]
                .as_str()
                .is_some_and(|number| !number.is_empty() && number == wanted_number)
            || row["email"]
                .as_str()
                .is_some_and(|email| !email.is_empty() && email.eq_ignore_ascii_case(wanted))
    };
    let mut matches: Vec<&Value> = scoped
        .iter()
        .copied()
        .filter(|row| row["registered"] == true && matches_row(row))
        .collect();
    if matches.is_empty() {
        matches = scoped.iter().copied().filter(matches_row).collect();
    }
    if matches.is_empty() {
        let saved: Vec<String> = scoped
            .iter()
            .filter(|row| row["registered"] == true)
            .map(|row| format_account_name(row))
            .collect();
        let detail = if saved.is_empty() {
            match agent_filter {
                Some(agent) => format!(
                    "No saved {} accounts found. Add one in Settings > Accounts.",
                    provider_title(agent)
                ),
                None => "No accounts are saved. Add one in Settings > Accounts.".to_string(),
            }
        } else {
            format!("Saved accounts: {}.", saved.join(", "))
        };
        return Err(CliError::Other(format!(
            "No saved account matches \"{wanted}\". {detail}"
        )));
    }
    if matches.len() > 1 {
        let names: Vec<String> = matches.iter().map(|row| format_account_name(row)).collect();
        return Err(CliError::Other(format!(
            "\"{wanted}\" matches more than one account: {}. Pass --agent claude or --agent codex to choose one.",
            names.join(", ")
        )));
    }
    Ok(matches[0])
}

fn finish_use_reset(
    outcome: &str,
    message: &str,
    row: &Value,
    reset: Option<Value>,
    json_output: bool,
) {
    let ok = outcome == "success";
    let (plain_label, status_code) = match outcome {
        "success" => ("Used", "used"),
        "nothingToReset" => ("Nothing to reset", "nothingToReset"),
        "noCredit" => ("No reset left", "noResetLeft"),
        _ => ("Failed", "failed"),
    };
    let fallback_message = match outcome {
        "success" => "Reset used. Your limits are fresh again.",
        "nothingToReset" => "Nothing to reset. No reset was used.",
        "noCredit" => "No limit reset is available.",
        _ => "The reset could not be completed.",
    };
    let message = if message.trim().is_empty() {
        fallback_message
    } else {
        message.trim()
    };
    let windows = account_windows_json(row);
    let usage = usage_text(row);
    let stale = row["usageStale"] == true;
    let resets = limit_resets(row, chrono::Utc::now());
    if json_output {
        let mut payload = json!({
            "ok": ok,
            "outcome": outcome,
            "status": status_code,
            "message": message,
            "account": {
                "id": row["id"],
                "provider": row["provider"],
                "number": row["number"],
                "email": row["email"],
                "name": row["name"],
                "state": row["state"],
            },
            "usage": usage,
            "usageStale": stale,
            "windows": windows,
            "limitResets": resets.to_json(),
        });
        if let Some(reset) = reset {
            payload["reset"] = reset;
        }
        print_json(&payload);
    } else {
        let account_name = format_account_name(row);
        // A reset limited to one model says so ("Used Fable reset"); an all-usage one adds nothing.
        let plain_label = match reset.as_ref().and_then(|reset| reset["scope"].as_str()) {
            Some(scope) if ok && !scope.is_empty() => format!("Used {scope} reset"),
            _ => plain_label.to_string(),
        };
        println!("{plain_label} ({account_name}): {message}");
        if usage.is_empty() {
            println!("Usage: no usage reading");
        } else if stale {
            println!("Usage: {usage} [last known]");
        } else {
            println!("Usage: {usage}");
        }
        if let Some(error) = &resets.error {
            println!("Limit resets: {error}");
        } else if let Some(text) = resets.text() {
            println!("Limit resets: {text}");
        } else {
            println!("Limit resets: none left");
        }
    }
    if !ok {
        crate::ghostex_cli::set_exit_code(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(week: f64, fable: f64, only_fable: &[bool]) -> Value {
        let resets: Vec<Value> = only_fable
            .iter()
            .enumerate()
            .map(|(index, only_fable)| {
                let mut reset = json!({
                    "id": format!("r{}", index + 1),
                    "expiresAt": format!("2099-03-0{}T12:00:00Z", index + 1),
                    "clears": ["five_hour", "seven_day", "seven_day_overage_included"],
                });
                if *only_fable {
                    reset["clears"] = json!(["seven_day_overage_included"]);
                    reset["scope"] = json!("Fable");
                }
                reset
            })
            .collect();
        json!({
            "provider": "claude", "resetCredits": resets.len(), "resetCreditDetails": resets,
            "usage": [
                {"id": "sevenDay", "label": "7d", "usedPercent": week},
                {"id": "Fable", "label": "Fable 7d", "model": "Fable", "usedPercent": fable},
            ],
        })
    }

    #[test]
    fn use_reset_picks_one_that_helps_and_leaves_an_idle_fable_reset_alone() {
        let picked = |row: &Value| {
            limit_resets(row, chrono::Utc::now())
                .pick()
                .map(|(number, _)| number)
        };
        assert_eq!(picked(&row(100., 0., &[true, true])), None);
        assert_eq!(picked(&row(60., 100., &[true, true])), Some(1));
        assert_eq!(picked(&row(100., 0., &[true, false])), Some(2));
        // Nothing ran out: the soonest for all usage, as before.
        assert_eq!(picked(&row(60., 0., &[false, false])), Some(1));
        // Fable ran out, and the one for all usage doesn't clear Fable's limit.
        let mut leaves_fable = row(60., 100., &[false]);
        leaves_fable["resetCreditDetails"][0]["clears"] = json!(["five_hour", "seven_day"]);
        assert_eq!(picked(&leaves_fable), None);
        let why = |row: &Value| limit_resets(row, chrono::Utc::now()).why_none(row);
        assert_eq!(
            why(&leaves_fable),
            "No reset it has clears the limit that ran out."
        );
        let mut only_short = row(100., 0., &[false]);
        only_short["resetCreditDetails"][0]["clears"] = json!(["five_hour"]);
        assert_eq!(picked(&only_short), None);
        // Its computer doesn't say what it clears: as before.
        let mut unsaid = row(100., 0., &[false]);
        unsaid["resetCreditDetails"][0]["clears"] = Value::Null;
        assert_eq!(picked(&unsaid), Some(1));
        let mut paused = row(60., 100., &[true]);
        paused["resetCreditDetails"][0]["note"] = json!("Paused by Anthropic for now.");
        assert_eq!(picked(&paused), None);
        assert!(why(&paused).contains("paused"));
    }

    #[test]
    fn status_says_what_resets_are_for_and_whether_they_help() {
        let text = |row: &Value| limit_resets(row, chrono::Utc::now()).text().unwrap();
        assert!(text(&row(100., 0., &[true, true]))
            .starts_with("2 resets for Fable, no help now (expire "));
        assert!(text(&row(60., 100., &[true])).starts_with("1 reset for Fable (expires "));
        let mixed = text(&row(100., 0., &[true, false]));
        assert!(
            mixed.starts_with("2 resets (expire ") && mixed.contains(", Fable"),
            "{mixed}"
        );
        let json = limit_resets(&row(100., 0., &[true, false]), chrono::Utc::now()).to_json();
        assert_eq!(json["resets"][0]["helpsNow"], json!(false));
        assert_eq!(json["resets"][1]["helpsNow"], json!(true));
    }
}
