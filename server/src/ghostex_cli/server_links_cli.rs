//! `ghostex computers add|remove|access`: server links between two computers' gxservers, with no
//! desktop app holding them (GitHub #674; CDXC:ServerLinks 2026-12-05 DECISION in
//! server/src/remote_access/server_links.rs). gxserver does the work (`/api/serverLinks`); this
//! starts it and follows it, saying what to approve and where.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::args::parse_args;
use super::code_boxes::code_lines;
use super::rpc::{call_gxserver_rpc, CliError, CliResult};

const ENDPOINT: &str = "/api/serverLinks";
const POLL_EVERY: Duration = Duration::from_secs(2);
/// A pairing waits for its approval about this long; the CLI stops following it after this.
const FOLLOW_FOR: Duration = Duration::from_secs(15 * 60);
/// Asks in a row gxserver here fails to answer before `add` stops following and says why.
const FAILED_ASKS_BEFORE_STOP: u32 = 5;

fn call(params: Value) -> CliResult<Value> {
    call_gxserver_rpc(ENDPOINT, &params, &super::args::Flags::default())
}

/// Every server link here; an error when gxserver couldn't be asked (never read as "no links").
fn try_links() -> CliResult<Vec<Value>> {
    let answer = call(json!({ "op": "list" }))?;
    Ok(answer
        .get("links")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// Every server link here, or none when gxserver couldn't be asked (for the summary only).
fn links() -> Vec<Value> {
    try_links().unwrap_or_default()
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn flag(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool) == Some(true)
}

/// What to compare, on lines of its own.
fn verification_lines(row: &Value) -> String {
    code_lines(Some(text(row, "pin")), &words(row.get("words")))
}

/// What to compare, inside a sentence.
fn verification_label(row: &Value) -> String {
    let pin = text(row, "pin");
    if !pin.is_empty() {
        return format!("PIN: {pin}");
    }
    let w = words(row.get("words"));
    if !w.is_empty() {
        return format!("words: {w}");
    }
    String::new()
}

fn words(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_array)
        .map(|words| {
            words
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default()
}

/// `ghostex computers add <code>`.
pub fn add(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let Some(code) = parsed.rest.first() else {
        return Err(CliError::Other(
            "Usage: ghostex computers add <code>\nRun ghostex computer-code on the other computer and paste the code it prints."
                .to_string(),
        ));
    };
    let started = call(json!({ "op": "add", "code": code }))?;
    let other = text(&started, "computerName").to_string();
    let server_id = text(&started, "serverId").to_string();
    let here = call(json!({ "op": "list" }))
        .ok()
        .and_then(|answer| {
            answer
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(crate::connected_computers::this_computer_name);
    println!(
        "Asked {other} to link with {here}. Approve it in Ghostex or on your phone, where it asks \"Let {here} link its agents with {other}?\"."
    );
    let check = verification_lines(&started);
    if !check.is_empty() {
        println!("Approve only if it shows the same:\n{check}");
    }
    // This computer has no owner yet, so the link back can't be approved here (gxserver words
    // it, CDXC:ServerLinks 2026-12-03 at `no_owner_refusal`): said now, not after the approval.
    let link_back_blocked = text(&started, "linkBackBlocked").to_string();
    if !link_back_blocked.is_empty() {
        println!("Only one way for now: agents here can use {other} once you approve, but {other} can't link back. {link_back_blocked}");
    }
    if parsed.flags.truthy("noWait") {
        return Ok(());
    }
    // Where the other computer's ask to link back waits: this computer's approvers, by name (a
    // headless server's paired phone, usually), as `ghostex computer-code` says (GitHub #1477).
    let link_back_place = call_gxserver_rpc(
        crate::security::SECURITY_STATUS_ENDPOINT,
        &json!({}),
        &parsed.flags,
    )
    .ok()
    .and_then(|status| super::rpc::where_to_approve(&status))
    .map(|place| {
        if place.contains("on your phone") {
            format!("{place} (on the phone, open {here} and look under Approvals)")
        } else {
            place
        }
    })
    .unwrap_or_else(|| "in Ghostex or on your phone".to_string());
    println!("Waiting for your approval. Press Ctrl+C to stop following (the link keeps going).");
    let deadline = Instant::now() + FOLLOW_FOR;
    let mut said_linked = false;
    let mut said_reverse = String::new();
    let mut failed_asks = 0;
    while Instant::now() < deadline {
        std::thread::sleep(POLL_EVERY);
        // A failed ask says nothing about the link: asked again, and after a few failures in a
        // row the real error is said (the link keeps going in gxserver either way).
        let rows = match try_links() {
            Ok(rows) => {
                failed_asks = 0;
                rows
            }
            Err(error) => {
                failed_asks += 1;
                if failed_asks < FAILED_ASKS_BEFORE_STOP {
                    continue;
                }
                return Err(CliError::Other(format!(
                    "Stopped following: gxserver here couldn't say where the link with {other} stands ({error}). The link keeps going: run ghostex computers to see it."
                )));
            }
        };
        let Some(row) = rows
            .into_iter()
            .find(|row| text(row, "serverId") == server_id)
        else {
            return Err(CliError::Other(format!(
                "The link with {other} was removed on {here} before it was approved (ghostex computers remove --force, or Remove in Settings › Devices), so its code no longer works. Run ghostex computers add again with a new code."
            )));
        };
        match text(&row, "state") {
            "ended" => {
                return Err(CliError::Other(format!(
                    "Not linked with {other}: {}",
                    text(&row, "error")
                )));
            }
            "linked" if !said_linked => {
                said_linked = true;
                println!("Approved: agents here can now use {other}.");
            }
            _ => {}
        }
        if said_linked {
            if flag(&row, "incoming") && flag(&row, "incomingLive") {
                println!("Linked both ways: agents on {other} can now use {here} too. Run ghostex computers to see it.");
                return Ok(());
            }
            if let Some(reverse) = row.get("reverse").filter(|reverse| !reverse.is_null()) {
                // Nothing more happens until this computer has an owner: said above already.
                if flag(reverse, "waitsForOwner") {
                    println!("Linked one way: agents on {here} can use {other}. {other} links back once {here} has an owner.");
                    return Ok(());
                }
                if flag(reverse, "denied") {
                    println!("Linked one way: agents on {here} can use {other}. Its ask to link back was denied, so agents on {other} can't use {here}.");
                    return Ok(());
                }
                let error = text(reverse, "error");
                // Approved, but not let in as a link (a terminal or an older app approved it):
                // it isn't asked again, so following it further shows nothing new.
                if flag(reverse, "refused") {
                    println!("Linked one way: agents on {here} can use {other}, but {other} wasn't let in to link back. {error}");
                    return Ok(());
                }
                let reverse_check = verification_label(reverse);
                let said = format!("{error}{reverse_check}");
                if said != said_reverse && !said.is_empty() {
                    said_reverse = said;
                    if error.is_empty() {
                        println!(
                            "Now {other} asks to link back. Approve it {link_back_place}, where it asks \"Let {other} link its agents with {here}?\", only if it shows the same:\n{}",
                            verification_lines(reverse)
                        );
                    } else {
                        println!("{other} couldn't be asked to link back yet ({error}). It is asked again in five minutes; then approve it {link_back_place}.");
                    }
                }
            }
        }
    }
    println!(
        "Stopped following. The link keeps going: run ghostex computers to see where it stands."
    );
    Ok(())
}

/// The server link row `wanted` names: its server id, or its name (exactly, then the start).
fn pick(wanted: &str) -> CliResult<Value> {
    let rows = try_links()?;
    let lower = wanted.trim().to_lowercase();
    let exact: Vec<&Value> = rows
        .iter()
        .filter(|row| text(row, "serverId") == wanted || text(row, "name").to_lowercase() == lower)
        .collect();
    let found: Vec<&Value> = if exact.is_empty() {
        rows.iter()
            .filter(|row| text(row, "name").to_lowercase().starts_with(&lower))
            .collect()
    } else {
        exact
    };
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(CliError::Other(format!(
            "No server link is called \"{wanted}\". Server links: {}.",
            if rows.is_empty() {
                "none".to_string()
            } else {
                rows.iter()
                    .map(|row| format!("{} ({})", text(row, "name"), text(row, "serverId")))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        ))),
        _ => Err(CliError::Other(format!(
            "\"{wanted}\" matches more than one server link. Use its server id."
        ))),
    }
}

/// What a server link row still waits for an approval on, in words: its own pairing, or the
/// other computer's ask to link back. `None` when nothing waits.
fn waiting_approval(row: &Value) -> Option<String> {
    let name = text(row, "name");
    if text(row, "state") == "pairing" {
        return Some(format!(
            "The link with {name} is still waiting for your approval ({})",
            verification_label(row)
        ));
    }
    let reverse = row.get("reverse").filter(|reverse| !reverse.is_null())?;
    let reverse_check = verification_label(reverse);
    // An ask to link back waits for its approval as long as any pairing does.
    let asked_at_ms = reverse
        .get("askedAtMs")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let still_waits = crate::security::now_ms() < asked_at_ms + FOLLOW_FOR.as_millis() as u64;
    // A card denied here is settled: nothing waits for it.
    (!flag(row, "incoming")
        && !flag(reverse, "denied")
        && text(reverse, "error").is_empty()
        && !reverse_check.is_empty()
        && still_waits)
        .then(|| {
            format!("{name} is still waiting for your approval to link back ({reverse_check})")
        })
}

/*
CDXC:ServerLinks 2026-12-03 DECISION:
User: "`ghostex computers remove` cancelled an in-flight pairing and expired the code the user had just pasted ('The link with orc is gone'). Don't cancel pending requests silently; warn or require a flag." A link that still waits for an approval (its own pairing, or the other computer's ask to link back) is removed only with `--force`, the flag `ghostex cloud delete` and `ghostex agents switch-account` use for "do it although something is still in flight"; without it nothing is removed and the refusal says what waits and how to cancel it. A link that is linked or ended is removed as before. The app's Remove button in Settings › Devices is a click on that row and is unchanged.
*/
/// `ghostex computers remove <name> [--force]`.
pub fn remove(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    // `--force=false` (no, off, 0) is off. `--force <name>` reads the name as the flag's value,
    // so a value that is not a yes/no word is the name, with --force on.
    let (force, forced_name) = match parsed.flags.text("force") {
        None => (false, None),
        Some(value) => match super::settings::parse_boolean(&value) {
            Some(on) => (on, None),
            None if value.trim().is_empty() => (true, None),
            None => (true, Some(value)),
        },
    };
    let Some(wanted) = parsed.rest.first().cloned().or(forced_name) else {
        return Err(CliError::Other(
            "Usage: ghostex computers remove <name> [--force]".to_string(),
        ));
    };
    let row = pick(&wanted)?;
    if !force {
        if let Some(waiting) = waiting_approval(&row) {
            return Err(CliError::Other(format!(
                "{waiting}. Removing it now cancels that pairing and its code stops working, so nothing was removed. Approve or deny it first, or run ghostex computers remove {wanted} --force to cancel it."
            )));
        }
    }
    let answer = call(json!({ "op": "remove", "serverId": text(&row, "serverId") }))?;
    let name = text(&row, "name");
    if flag(&answer, "told") || !flag(&row, "outgoing") {
        println!("Ended the server link with {name}, on both computers.");
    } else {
        println!(
            "Ended the server link with {name} here. {name} couldn't be reached, so it ends its side the next time it reaches this computer."
        );
    }
    Ok(())
}

/// `ghostex computers access <name> on|off`.
pub fn access(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let (Some(wanted), Some(switch)) = (parsed.rest.first(), parsed.rest.get(1)) else {
        return Err(CliError::Other(
            "Usage: ghostex computers access <name> on|off".to_string(),
        ));
    };
    let on = match switch.as_str() {
        "on" => true,
        "off" => false,
        _ => {
            return Err(CliError::Other(
                "Usage: ghostex computers access <name> on|off".to_string(),
            ))
        }
    };
    let row = pick(wanted)?;
    call(json!({ "op": "setAgentAccess", "serverId": text(&row, "serverId"), "on": on }))?;
    println!(
        "Agent access with {} is {}.",
        text(&row, "name"),
        if on { "on" } else { "off" }
    );
    Ok(())
}

/// Whether a server link (not the desktop app) connects this computer with `server_id`.
pub(crate) fn is_server_link(server_id: &str) -> bool {
    links().iter().any(|row| text(row, "serverId") == server_id)
}

/// The server links under `ghostex computers`' table.
pub fn print_summary() {
    let rows = links();
    if rows.is_empty() {
        return;
    }
    println!("\nServer links (kept by gxserver here, no app needed):");
    for row in rows {
        let state = match text(&row, "state") {
            "pairing" => format!("waiting for approval ({})", verification_label(&row)),
            "ended" => format!("ended: {}", text(&row, "error")),
            _ if !flag(&row, "agentAccess") => "Agent access off".to_string(),
            _ => match (flag(&row, "outgoing"), flag(&row, "incoming")) {
                (true, true) => "linked both ways".to_string(),
                (true, false)
                    if row
                        .get("reverse")
                        .is_some_and(|reverse| flag(reverse, "denied")) =>
                {
                    "linked from here; its link back was denied".to_string()
                }
                (true, false)
                    if row
                        .get("reverse")
                        .is_some_and(|reverse| flag(reverse, "refused")) =>
                {
                    "linked from here; its link back wasn't let in (run ghostex computers add again)"
                        .to_string()
                }
                (true, false) => "linked from here; waiting for it to link back".to_string(),
                (false, true) => "it reaches here; not linked from here".to_string(),
                (false, false) => "not linked".to_string(),
            },
        };
        println!(
            "  {}\t{}\t{state}",
            text(&row, "name"),
            text(&row, "serverId")
        );
    }
}
