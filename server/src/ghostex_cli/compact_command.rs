//! `ghostex compact-command <session>`: compacts a session's conversation with its agent's own
//! `/compact` (Claude Code and Codex) and waits until the agent wrote the compaction down. gxserver decides
//! who may and refuses a busy session, with the same checks as `clear-command`
//! (server/src/server/session_clear_http.rs, CDXC:Cli 2026-12-16); this side finds the
//! session, refuses to run as your terminal from an agent that dropped its session variables, and
//! asks gxserver how the compaction is going.

use std::thread::sleep;
use std::time::{Duration, Instant};

use ghostex_agent_tools::session_token;
use serde_json::{json, Value};

use crate::ghostex_cli::args::{parse_args, Flags};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};
use crate::ghostex_cli::{selector, usage};

const ENDPOINT: &str = "/api/compactSessionConversation";
const PROGRESS_ENDPOINT: &str = "/api/sessionCompactionProgress";
/// How long a sleeping session may take to wake and take the command.
const WAIT_SLEEPING: Duration = Duration::from_secs(120);
/// How long a compaction may take before the command stops waiting for it.
const WAIT_COMPACTION: Duration = Duration::from_secs(600);
/// How long the session may be idle with no compaction written down before saying it was not seen.
const WAIT_IDLE: Duration = Duration::from_secs(30);
/// How long the turn may take to end once its compaction is written down. Work that goes on longer
/// is the next message's.
const WAIT_TURN_END: Duration = Duration::from_secs(10);
/// The exit code for a command that was typed but whose compaction was not seen to run or end.
const EXIT_SENT_UNCONFIRMED: i32 = 2;

fn timeout(flags: &Flags) -> Option<Duration> {
    flags
        .number("timeout")
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(Duration::from_secs_f64)
}

/// How the wait for the compaction ended.
enum Watched {
    /// The agent wrote the compaction down and is out of work again.
    Finished,
    /// The session is idle and no compaction was written down.
    NotSeen,
    /// It was still busy when the wait ran out.
    StillRunning,
}

/// Waits for the compaction asked for at `since` (the send answer's `sentAt`).
fn watch_compaction(session: &Value, since: &Value, limit: Duration, flags: &Flags) -> Watched {
    let params = json!({
        "projectId": session["projectId"],
        "sessionId": session["sessionId"],
        "since": since,
    });
    let started = Instant::now();
    let mut seen_busy = false;
    let mut idle_since = started;
    let mut recorded_at = None;
    loop {
        sleep(Duration::from_millis(1_000));
        // A look that fails (gxserver restarting) says nothing; the next one does.
        if let Ok(progress) = call_gxserver_rpc(PROGRESS_ENDPOINT, &params, flags) {
            let busy = progress["busy"] == json!(true);
            if busy {
                seen_busy = true;
                idle_since = Instant::now();
            }
            match progress["compacted"].as_bool() {
                Some(true) => {
                    let recorded = *recorded_at.get_or_insert_with(Instant::now);
                    if !busy || recorded.elapsed() >= WAIT_TURN_END {
                        return Watched::Finished;
                    }
                }
                // No history to read: all there is to go by is that it worked and stopped.
                None if seen_busy && idle_since.elapsed() >= WAIT_TURN_END => {
                    return Watched::Finished;
                }
                _ if idle_since.elapsed() >= WAIT_IDLE => return Watched::NotSeen,
                _ => {}
            }
        }
        if started.elapsed() >= limit {
            return if seen_busy {
                Watched::StillRunning
            } else {
                Watched::NotSeen
            };
        }
    }
}

pub fn compact_command(args: &[String]) -> CliResult<()> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help" | "help"))
    {
        println!("{}", usage::compact_command_usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    // `--timeout` is this command's wait in seconds; the gxserver calls read a `timeout` flag as
    // their own limit in milliseconds (clear_command.rs), so they get the flags without it.
    let wait_flags = &parsed.flags;
    let mut rpc_flags = parsed.flags.clone();
    rpc_flags.0.remove("timeout");
    let flags = &rpc_flags;
    let selector_text = selector::session_selector_from_args(&parsed.rest, flags)
        .ok_or_else(|| CliError::Other(usage::compact_command_usage()))?;
    // CDXC:Security 2026-11-20 WHY in clear_command.rs: without its session's `gxs_` token an
    // agent in a Ghostex pane would act as you.
    let holds_session_token = session_token::held().is_token();
    if !holds_session_token && crate::agent_hooks::caller_ancestry().in_session_pane {
        return Err(CliError::Other("This runs inside a Ghostex session but without its session token (GHOSTEX_SESSION_TOKEN_FILE), so the compaction would run as yours. Run it from the agent's own shell, or from your own terminal outside Ghostex.".into()));
    }
    let session = selector::resolve_cli_session_selector(&selector_text, flags)?;
    let params = json!({ "projectId": session["projectId"], "sessionId": session["sessionId"] });
    let mut answer = call_gxserver_rpc(ENDPOINT, &params, flags)?;
    if answer["delivery"] == "waking" {
        // A sleeping session is only woken; the command is typed once its agent is up.
        let deadline = Instant::now() + timeout(wait_flags).unwrap_or(WAIT_SLEEPING);
        loop {
            if Instant::now() >= deadline {
                return Err(CliError::Other("The session was asleep and did not wake in time, so nothing was typed. Try again in a moment.".into()));
            }
            sleep(Duration::from_secs(2));
            match call_gxserver_rpc(ENDPOINT, &params, flags) {
                Ok(next) if next["delivery"] == "waking" => {}
                Ok(next) => {
                    answer = next;
                    break;
                }
                Err(CliError::Rpc { response, .. }) if response["error"] == "inputBoxNotReady" => {}
                Err(error) => return Err(error),
            }
        }
    }
    let reference = session["globalRef"]
        .as_str()
        .or_else(|| session["sessionId"].as_str())
        .unwrap_or_default()
        .to_string();
    let command = answer["command"].as_str().unwrap_or("/compact").to_string();
    let before = answer["contextTokens"].as_u64();
    let watched = (!flags.truthy("noWait")).then(|| {
        if answer["compacted"] == json!(true) {
            return Watched::Finished;
        }
        watch_compaction(
            &session,
            &answer["sentAt"],
            timeout(wait_flags).unwrap_or(WAIT_COMPACTION),
            flags,
        )
    });
    let status = match &watched {
        None => "sent",
        Some(Watched::Finished) => "compacted",
        Some(Watched::NotSeen) => "sentNotConfirmed",
        Some(Watched::StillRunning) => "stillCompacting",
    };
    if flags.truthy("json") {
        print_json(&json!({
            "ok": true,
            "session": reference,
            "command": command,
            "delivery": answer["delivery"],
            "status": status,
            "contextTokensBefore": before.map_or(Value::Null, |tokens| json!(tokens)),
        }));
    } else {
        let size = before
            .map(|tokens| {
                format!(
                    " ({} before)",
                    crate::carry_on_compaction::short_tokens(tokens)
                )
            })
            .unwrap_or_default();
        match &watched {
            None => println!("Sent {command} to {reference}{size}; not waiting for it to finish."),
            Some(Watched::Finished) => println!("Compacted {reference} with {command}{size}."),
            Some(Watched::NotSeen) => println!(
                "Sent {command} to {reference}{size}, but no compaction was seen. Check the session before sending it new work."
            ),
            Some(Watched::StillRunning) => println!(
                "Sent {command} to {reference}{size}; it is still compacting. A message sent now waits until it ends."
            ),
        }
    }
    if matches!(watched, Some(Watched::NotSeen | Watched::StillRunning)) {
        crate::ghostex_cli::set_exit_code(EXIT_SENT_UNCONFIRMED);
    }
    Ok(())
}
